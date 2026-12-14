import Foundation
import MoshpitKit
import Observation
import UIKit

/// Per-host override controlling whether background warm auto-connect dials it.
enum AutoConnectPolicy: String, Codable, CaseIterable {
    case automatic
    case pinned
    case manual

    var label: String {
        switch self {
        case .automatic: return String(localized: "Automatic")
        case .pinned: return String(localized: "Always Keep Connected")
        case .manual: return String(localized: "Manual Only")
        }
    }
}

/// Manages warm working-set background connections without prompting or flooding.
///
/// Eligible previously connected hosts (up to `maxWarmHosts`) are reconnected quietly
/// on launch, foreground return, and network changes, while explicit user disconnects
/// persist in `pausedIds` until the user opens the host again.
@Observable
@MainActor
final class AutoConnectCoordinator {
    static let shared = AutoConnectCoordinator()

    static let maxWarmHosts = 5
    static let maxConcurrentHandshakes = 3
    private static let backoffDelays: [Duration] = [.seconds(3), .seconds(12), .seconds(45)]

    private static let enabledKey = "moshpit.autoconnect.enabled"
    private static let pausedKey = "moshpit.autoconnect.pausedIds"
    private static let overridesKey = "moshpit.autoconnect.overrides"

    @ObservationIgnored private let defaults: UserDefaults

    /// Global toggle for warm background auto-connect (default: true).
    var enabled: Bool {
        didSet {
            defaults.set(enabled, forKey: Self.enabledKey)
            revision &+= 1
        }
    }

    /// Monotonically incremented whenever persisted policy or pause state changes.
    private(set) var revision = 0

    @ObservationIgnored private var pausedIds: Set<UUID> = []
    @ObservationIgnored private var overrides: [UUID: AutoConnectPolicy] = [:]

    // MARK: Runtime scheduling state

    @ObservationIgnored private var inFlight = Set<UUID>()
    @ObservationIgnored private var activeSlots = 0
    @ObservationIgnored private var slotWaiters: [CheckedContinuation<Void, Never>] = []
    @ObservationIgnored private var retryCounts: [UUID: Int] = [:]
    @ObservationIgnored private var retryTasks: [UUID: Task<Void, Never>] = [:]
    @ObservationIgnored private var dormantAtNetworkGen: [UUID: Int] = [:]
    @ObservationIgnored private var networkGen = 0
    @ObservationIgnored private var backgroundedAt: Date?
    @ObservationIgnored private var biometryCancelledThisForeground = false
    @ObservationIgnored private var accessCache: [String: KeychainService.SecretAccess] = [:]
    @ObservationIgnored private var probeTask: Task<Void, Never>?

    private init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        if defaults.object(forKey: Self.enabledKey) != nil {
            self.enabled = defaults.bool(forKey: Self.enabledKey)
        } else {
            self.enabled = true
        }
        if let rawPaused = defaults.stringArray(forKey: Self.pausedKey) {
            self.pausedIds = Set(rawPaused.compactMap(UUID.init(uuidString:)))
        }
        if let rawOverrides = defaults.dictionary(forKey: Self.overridesKey) as? [String: String] {
            var parsed: [UUID: AutoConnectPolicy] = [:]
            for (k, v) in rawOverrides {
                if let id = UUID(uuidString: k), let policy = AutoConnectPolicy(rawValue: v) {
                    parsed[id] = policy
                }
            }
            self.overrides = parsed
        }
    }

    // MARK: - Policy & Pause State

    func policy(for id: UUID) -> AutoConnectPolicy {
        overrides[id] ?? .automatic
    }

    func setPolicy(_ policy: AutoConnectPolicy, for id: UUID) {
        if policy == .automatic {
            overrides.removeValue(forKey: id)
        } else {
            overrides[id] = policy
        }
        saveOverrides()
        if policy == .manual {
            cancelRetries(for: id)
        } else {
            pausedIds.remove(id)
            savePaused()
            dormantAtNetworkGen.removeValue(forKey: id)
            retryCounts.removeValue(forKey: id)
        }
        revision &+= 1
    }

    func markPaused(_ id: UUID) {
        cancelRetries(for: id)
        dormantAtNetworkGen.removeValue(forKey: id)
        retryCounts.removeValue(forKey: id)
        if pausedIds.insert(id).inserted {
            savePaused()
            revision &+= 1
        }
    }

    func markActive(_ id: UUID) {
        cancelRetries(for: id)
        dormantAtNetworkGen.removeValue(forKey: id)
        retryCounts.removeValue(forKey: id)
        if pausedIds.remove(id) != nil {
            savePaused()
            revision &+= 1
        }
    }

    // MARK: - App Lifecycle & Network Events

    func onBackground() {
        backgroundedAt = Date()
        probeTask?.cancel()
        probeTask = nil
        for task in retryTasks.values {
            task.cancel()
        }
        retryTasks.removeAll()
    }

    func onForeground(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                      keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                      themes: ThemeStore, monitor: AgentActivityMonitor) {
        biometryCancelledThisForeground = false
        accessCache.removeAll()
        probeTask?.cancel()
        probeTask = nil
        if let left = backgroundedAt, Date().timeIntervalSince(left) > 60 {
            dormantAtNetworkGen.removeAll()
        }
        backgroundedAt = nil
        scheduleIfNeeded(connections: connections, store: store, keys: keys, keychain: keychain,
                         hub: hub, settings: settings, themes: themes, monitor: monitor)
    }

    func onNetworkChanged(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                          keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                          themes: ThemeStore, monitor: AgentActivityMonitor) {
        networkGen &+= 1
        dormantAtNetworkGen.removeAll()
        retryCounts.removeAll()
        cancelAllRetries()
        scheduleIfNeeded(connections: connections, store: store, keys: keys, keychain: keychain,
                         hub: hub, settings: settings, themes: themes, monitor: monitor)
    }

    func refreshDormant(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                        keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                        themes: ThemeStore, monitor: AgentActivityMonitor) {
        networkGen &+= 1
        dormantAtNetworkGen.removeAll()
        retryCounts.removeAll()
        accessCache.removeAll()
        probeTask?.cancel()
        probeTask = nil
        cancelAllRetries()
        scheduleIfNeeded(connections: connections, store: store, keys: keys, keychain: keychain,
                         hub: hub, settings: settings, themes: themes, monitor: monitor)
    }

    // MARK: - Scheduling & Biometry Storm Guard

    func scheduleIfNeeded(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                          keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                          themes: ThemeStore, monitor: AgentActivityMonitor) {
        guard enabled else { return }
        guard UIApplication.shared.applicationState != .background else { return }
        guard ProtectedDataFlag.app.isAvailable else { return }

        let refsToProbe = uncachedRefs(in: connections)
        if refsToProbe.isEmpty {
            dispatchWarmSet(connections: connections, store: store, keys: keys, hub: hub,
                            settings: settings, themes: themes, monitor: monitor)
            return
        }

        probeTask?.cancel()
        probeTask = Task { @MainActor [weak self] in
            let probed = await keychain.secretAccess(forRefs: refsToProbe)
            guard let self, !Task.isCancelled else { return }
            for (ref, access) in probed {
                self.accessCache[ref] = access
            }
            self.probeTask = nil
            self.dispatchWarmSet(connections: store.connections, store: store, keys: keys, hub: hub,
                                 settings: settings, themes: themes, monitor: monitor)
        }
    }

    private func uncachedRefs(in connections: [ServerConnection]) -> [String] {
        var seen = Set<String>()
        var refs: [String] = []
        let connById = Dictionary(uniqueKeysWithValues: connections.map { ($0.id, $0) })

        func appendIfNeeded(_ conn: ServerConnection) {
            if conn.sshKeyId == nil, let ref = conn.keychainRef, accessCache[ref] == nil {
                if seen.insert(ref).inserted { refs.append(ref) }
            }
        }

        for conn in connections where conn.jumpHostOnly != true {
            appendIfNeeded(conn)
            if let via = conn.viaConnectionId, let jump = connById[via] {
                appendIfNeeded(jump)
            }
        }
        return refs
    }

    private func dispatchWarmSet(connections: [ServerConnection], store: ConnectionStore,
                                 keys: SSHKeyStore, hub: SessionHub, settings: AppSettings,
                                 themes: ThemeStore, monitor: AgentActivityMonitor) {
        guard enabled else { return }
        guard UIApplication.shared.applicationState != .background else { return }
        guard ProtectedDataFlag.app.isAvailable else { return }

        let targets = selectWarmSet(connections: connections, store: store, keys: keys)
        var started = 0
        for conn in targets {
            let id = conn.id
            if dormantAtNetworkGen[id] == networkGen { continue }
            if inFlight.contains(id) { continue }
            if retryTasks[id] != nil { continue }
            if isAlreadyAliveOrDialing(id: id, hub: hub) { continue }

            started += 1
            inFlight.insert(id)
            let gen = networkGen
            Task { @MainActor [weak self] in
                guard let self else { return }
                await self.dialQuietly(connection: conn, networkGen: gen, store: store, keys: keys,
                                       hub: hub, settings: settings, themes: themes, monitor: monitor)
            }
        }
        if started > 0 {
            Log.ssh.info("autoconnect: selected=\(targets.count, privacy: .public) started=\(started, privacy: .public)")
        }
    }

    /// Picks up to `maxWarmHosts` eligible hosts while preventing Face ID storms:
    /// unlocked keys all proceed; hardware SEP keys are skipped; biometry-protected
    /// items allow at most ONE shared credential group (single-flight 1 prompt).
    func selectWarmSet(connections: [ServerConnection], store: ConnectionStore,
                       keys: SSHKeyStore) -> [ServerConnection] {
        let keyById = Dictionary(uniqueKeysWithValues: keys.keys.map { ($0.id, $0) })
        let connById = Dictionary(uniqueKeysWithValues: connections.map { ($0.id, $0) })

        enum AuthClass {
            case unlocked
            case biometry(groupKey: String)
            case skip
        }

        func authClass(for conn: ServerConnection) -> AuthClass {
            if store.secretMissing.contains(conn.id) { return .skip }
            if let via = conn.viaConnectionId {
                guard let jump = connById[via], !store.secretMissing.contains(jump.id) else {
                    return .skip
                }
                if jump.authMethod == .key, jump.sshKeyAlgorithm == .seP256 { return .skip }
                if let jumpKeyId = jump.sshKeyId {
                    guard let jumpKey = keyById[jumpKeyId], !jumpKey.missing else { return .skip }
                    if jumpKey.algorithm == .seP256 || jumpKey.requireBiometry { return .skip }
                } else {
                    guard let jRef = jump.keychainRef, accessCache[jRef] == .unlocked else {
                        return .skip
                    }
                }
            }
            if conn.authMethod == .key {
                if conn.sshKeyAlgorithm == .seP256 { return .skip }
                if let keyId = conn.sshKeyId {
                    guard let record = keyById[keyId], !record.missing else { return .skip }
                    if record.algorithm == .seP256 { return .skip }
                    if record.requireBiometry {
                        let ref = record.keychainRef ?? conn.keychainRef ?? record.id.uuidString
                        return .biometry(groupKey: ref)
                    }
                    return .unlocked
                }
            }
            guard let ref = conn.keychainRef else { return .skip }
            switch accessCache[ref] {
            case .unlocked:
                return .unlocked
            case .biometryRequired:
                return .biometry(groupKey: ref)
            case .missing, nil:
                return .skip
            }
        }

        let ordered = connections.filter { conn in
            guard conn.jumpHostOnly != true else { return false }
            guard conn.lastConnectedAt != nil || policy(for: conn.id) == .pinned else { return false }
            guard !pausedIds.contains(conn.id) else { return false }
            guard policy(for: conn.id) != .manual else { return false }
            guard !ConnectionDeletion.isUnderWay(conn.id) else { return false }
            return true
        }.sorted { lhs, rhs in
            let lPinned = policy(for: lhs.id) == .pinned
            let rPinned = policy(for: rhs.id) == .pinned
            if lPinned != rPinned { return lPinned }
            return (lhs.lastConnectedAt ?? .distantPast) > (rhs.lastConnectedAt ?? .distantPast)
        }

        var biometryCounts: [String: Int] = [:]
        var biometryItems: [(ServerConnection, String)] = []

        for conn in ordered {
            switch authClass(for: conn) {
            case .biometry(let groupKey):
                if !biometryCancelledThisForeground {
                    biometryCounts[groupKey, default: 0] += 1
                    biometryItems.append((conn, groupKey))
                }
            case .unlocked, .skip:
                break
            }
        }

        let chosenBiometryGroup: String? = biometryCounts.max { lhs, rhs in
            if lhs.value != rhs.value { return lhs.value < rhs.value }
            // Prefer the group appearing earliest in `ordered` (`> priority`).
            let lIdx = biometryItems.firstIndex { $0.1 == lhs.key } ?? Int.max
            let rIdx = biometryItems.firstIndex { $0.1 == rhs.key } ?? Int.max
            return lIdx > rIdx
        }?.key

        var eligible: [ServerConnection] = []
        for conn in ordered {
            switch authClass(for: conn) {
            case .unlocked:
                eligible.append(conn)
            case .biometry(let groupKey):
                if !biometryCancelledThisForeground, groupKey == chosenBiometryGroup {
                    eligible.append(conn)
                }
            case .skip:
                break
            }
            if eligible.count >= Self.maxWarmHosts { break }
        }
        Log.ssh.info("autoconnect: ordered=\(ordered.count, privacy: .public) selected=\(eligible.count, privacy: .public)")
        return eligible
    }

    // MARK: - Execution & Silent Backoff

    private func isAlreadyAliveOrDialing(id: UUID, hub: SessionHub) -> Bool {
        guard let existing = hub.sessions[id] else { return false }
        switch existing.viewModel.status {
        case .connecting, .connected, .reconnecting:
            return true
        case .idle, .failed, .disconnected, .ended:
            return false
        }
    }

    private func dialQuietly(connection: ServerConnection, networkGen gen: Int,
                             store: ConnectionStore, keys: SSHKeyStore, hub: SessionHub,
                             settings: AppSettings, themes: ThemeStore,
                             monitor: AgentActivityMonitor) async {
        let id = connection.id
        defer { inFlight.remove(id) }

        await acquireSlot()
        defer { releaseSlot() }

        guard enabled,
              UIApplication.shared.applicationState != .background,
              !pausedIds.contains(id),
              policy(for: id) != .manual,
              !ConnectionDeletion.isUnderWay(id),
              gen == networkGen,
              !isAlreadyAliveOrDialing(id: id, hub: hub) else { return }

        let latest = store.saved(id) ?? connection
        let session = hub.prepare(latest)
        guard hub.visibleSession !== session else { return }

        let theme = themes.theme(id: settings.themeId)
        await hub.start(session, theme: theme, fontSize: settings.fontSize, fontName: settings.fontName,
                        cursorShape: settings.cursorShape, cursorColorId: settings.cursorColorId,
                        cursorBlink: settings.cursorBlink, quietAuto: true)

        if case .connected = session.viewModel.status {
            retryCounts.removeValue(forKey: id)
            dormantAtNetworkGen.removeValue(forKey: id)
            monitor.trackWhenReady(connection: latest, session: session)
            HostCare.shared.tend(latest)
            return
        }

        if session.lastFailureBiometryCancelled {
            biometryCancelledThisForeground = true
        }
        let retryable = session.lastFailureRetryable && !session.lastFailureBiometryCancelled
        await hub.retireQuietFailure(id)

        guard hub.visibleSession !== session,
              retryable,
              enabled,
              UIApplication.shared.applicationState != .background,
              !pausedIds.contains(id),
              policy(for: id) != .manual,
              gen == networkGen else { return }

        let attempt = retryCounts[id] ?? 0
        if attempt < Self.backoffDelays.count {
            retryCounts[id] = attempt + 1
            let delay = Self.backoffDelays[attempt]
            retryTasks[id] = Task { @MainActor [weak self] in
                try? await Task.sleep(for: delay)
                guard let self, !Task.isCancelled else { return }
                self.retryTasks.removeValue(forKey: id)
                guard !self.inFlight.contains(id), self.networkGen == gen else { return }
                self.inFlight.insert(id)
                await self.dialQuietly(connection: latest, networkGen: gen, store: store, keys: keys,
                                       hub: hub, settings: settings, themes: themes, monitor: monitor)
            }
        } else {
            dormantAtNetworkGen[id] = gen
        }
    }

    // MARK: - Concurrency Semaphore & Persistence Helpers

    private func acquireSlot() async {
        if activeSlots < Self.maxConcurrentHandshakes {
            activeSlots += 1
            return
        }
        await withCheckedContinuation { continuation in
            slotWaiters.append(continuation)
        }
    }

    private func releaseSlot() {
        if !slotWaiters.isEmpty {
            let next = slotWaiters.removeFirst()
            next.resume()
        } else {
            activeSlots = max(0, activeSlots - 1)
        }
    }

    private func cancelRetries(for id: UUID) {
        retryTasks.removeValue(forKey: id)?.cancel()
    }

    private func cancelAllRetries() {
        for task in retryTasks.values {
            task.cancel()
        }
        retryTasks.removeAll()
    }

    private func savePaused() {
        defaults.set(pausedIds.map(\.uuidString).sorted(), forKey: Self.pausedKey)
    }

    private func saveOverrides() {
        var encoded: [String: String] = [:]
        for (id, policy) in overrides {
            encoded[id.uuidString] = policy.rawValue
        }
        defaults.set(encoded, forKey: Self.overridesKey)
    }
}
