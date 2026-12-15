import Foundation
import MoshpitFFI
import MoshpitKit
import Observation
import UIKit

/// High-level failure bucket for auto-connect retry, cooldown, circuit-breaking,
/// and compact SAVED-row status feedback.
enum SessionFailureClass: String, Codable, Equatable {
    case dns
    case refused
    case auth
    case hostKey
    case config
    case timeout
    case biometry
    case transient

    var homeQuietFailure: QuietFailureValue {
        switch self {
        case .dns: return .dns
        case .refused: return .refused
        case .auth: return .auth
        case .hostKey: return .hostKey
        case .config: return .config
        case .timeout: return .timeout
        case .biometry: return .biometry
        case .transient: return .other
        }
    }
}

/// Persisted per-connection circuit breaker and cooldown state keyed by `UUID`
/// and bound to `specFingerprint` so spec edits invalidate stale failures.
struct FailureRecord: Codable, Equatable {
    var specFingerprint: String
    var consecutiveFailures: Int
    var lastFailureClass: SessionFailureClass
    var lastFailureAt: Date
    var cooldownUntil: Date
}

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
    private static let backoffBaseSeconds: [Double] = [2, 6]
    private static let dnsRecheckDelaySeconds: Double = 3
    private static let transientCooldownSeconds: [TimeInterval] = [5 * 60, 10 * 60, 20 * 60, 60 * 60]
    private static let biometryCooldownSeconds: TimeInterval = 30 * 60
    private static let dnsNetworkRetryWindow: TimeInterval = 10 * 60
    private static let maxFailureHistoryEntries = 100

    private static let enabledKey = "moshpit.autoconnect.enabled"
    private static let pausedKey = "moshpit.autoconnect.pausedIds"
    private static let overridesKey = "moshpit.autoconnect.overrides"
    private static let failureHistoryKey = "moshpit.autoconnect.failureHistory"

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
    /// Monotonically incremented whenever persisted failure/circuit records change.
    private(set) var failureHistoryVersion = 0

    @ObservationIgnored private var pausedIds: Set<UUID> = []
    @ObservationIgnored private var overrides: [UUID: AutoConnectPolicy] = [:]
    @ObservationIgnored private var failureHistory: [String: FailureRecord] = [:]

    // MARK: Runtime scheduling state

    @ObservationIgnored private var inFlight = Set<UUID>()
    @ObservationIgnored private var activeSlots = 0
    @ObservationIgnored private var slotWaiters: [CheckedContinuation<Void, Never>] = []
    @ObservationIgnored private var busyBuckets = Set<String>()
    @ObservationIgnored private var bucketWaiters: [String: [CheckedContinuation<Void, Never>]] = [:]
    @ObservationIgnored private var retryCounts: [UUID: Int] = [:]
    @ObservationIgnored private var retryTasks: [UUID: Task<Void, Never>] = [:]
    @ObservationIgnored private var dormantAtNetworkGen: [UUID: Int] = [:]
    @ObservationIgnored private var networkGen = 0
    @ObservationIgnored private var biometryCancelledThisForeground = false
    @ObservationIgnored private var accessCache: [String: KeychainService.SecretAccess] = [:]
    @ObservationIgnored private var probeTask: Task<Void, Never>?
    @ObservationIgnored private var batchBiometryTask: Task<Bool, Never>?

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
        if let data = defaults.data(forKey: Self.failureHistoryKey),
           let decoded = try? JSONDecoder().decode([String: FailureRecord].self, from: data) {
            self.failureHistory = decoded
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

    /// Suppresses automatic reconnects for the current network generation
    /// until pull-to-refresh, spec edit, or an explicit user connect.
    func markDormantForCurrentGen(_ id: UUID) {
        cancelRetries(for: id)
        retryCounts.removeValue(forKey: id)
        dormantAtNetworkGen[id] = networkGen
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

    // MARK: - Persistent Failure History & Circuit Breaker

    func validFailureRecord(for connection: ServerConnection,
                            in connections: [ServerConnection]) -> FailureRecord? {
        let key = connection.id.uuidString
        guard let record = failureHistory[key] else { return nil }
        let fingerprint = connection.specFingerprint(in: connections)
        if record.specFingerprint != fingerprint {
            failureHistory.removeValue(forKey: key)
            saveFailureHistory()
            failureHistoryVersion &+= 1
            return nil
        }
        return record
    }

    func isBlockedByCircuitOrCooldown(_ connection: ServerConnection,
                                      in connections: [ServerConnection],
                                      now: Date = Date()) -> Bool {
        guard let record = validFailureRecord(for: connection, in: connections) else { return false }
        return record.cooldownUntil > now
    }

    func quietFailure(for connection: ServerConnection,
                      in connections: [ServerConnection],
                      now: Date = Date()) -> QuietFailureValue? {
        guard let record = validFailureRecord(for: connection, in: connections) else { return nil }
        let permanentlyBroken = record.cooldownUntil == .distantFuture
        if permanentlyBroken || record.cooldownUntil > now {
            return record.lastFailureClass.homeQuietFailure
        }
        return nil
    }

    func onSpecChanged(for id: UUID) {
        cancelRetries(for: id)
        inFlight.remove(id)
        retryCounts.removeValue(forKey: id)
        dormantAtNetworkGen.removeValue(forKey: id)
        if pausedIds.remove(id) != nil {
            savePaused()
            revision &+= 1
        }
        if failureHistory.removeValue(forKey: id.uuidString) != nil {
            saveFailureHistory()
            failureHistoryVersion &+= 1
        }
    }

    func recordSuccess(for id: UUID) {
        retryCounts.removeValue(forKey: id)
        dormantAtNetworkGen.removeValue(forKey: id)
        if failureHistory.removeValue(forKey: id.uuidString) != nil {
            saveFailureHistory()
            failureHistoryVersion &+= 1
        }
    }

    func purge(for id: UUID) {
        cancelRetries(for: id)
        inFlight.remove(id)
        retryCounts.removeValue(forKey: id)
        dormantAtNetworkGen.removeValue(forKey: id)
        if pausedIds.remove(id) != nil {
            savePaused()
            revision &+= 1
        }
        if overrides.removeValue(forKey: id) != nil {
            saveOverrides()
            revision &+= 1
        }
        if failureHistory.removeValue(forKey: id.uuidString) != nil {
            saveFailureHistory()
            failureHistoryVersion &+= 1
        }
    }

    /// Immediately dials a single saved host after a dial-critical edit
    /// without waiting for `lastConnectedAt != nil`, subject to `enabled`,
    /// per-host policy, and the 6 s quiet dial timeout / circuit breaker.
    func reconnectAfterEdit(_ connection: ServerConnection,
                            connections: [ServerConnection],
                            store: ConnectionStore,
                            keys: SSHKeyStore,
                            keychain: KeychainService,
                            hub: SessionHub,
                            settings: AppSettings,
                            themes: ThemeStore,
                            monitor: AgentActivityMonitor) {
        let id = connection.id
        onSpecChanged(for: id)
        guard enabled,
              UIApplication.shared.applicationState != .background,
              ProtectedDataFlag.app.isAvailable,
              connection.jumpHostOnly != true,
              policy(for: id) != .manual,
              !ConnectionDeletion.isUnderWay(id),
              !store.secretMissing.contains(id) else { return }

        if let ref = connection.keychainRef, connection.sshKeyId == nil,
           accessCache[ref] == nil || accessCache[ref] == .locked {
            guard !inFlight.contains(id), !isAlreadyAliveOrDialing(id: id, hub: hub) else { return }
            inFlight.insert(id)
            let gen = networkGen
            Task { @MainActor [weak self] in
                let probed = await keychain.secretAccess(forRefs: [ref])
                guard let self else { return }
                if let access = probed[ref], access != .locked {
                    self.accessCache[ref] = access
                }
                guard self.networkGen == gen,
                      !self.pausedIds.contains(id),
                      self.policy(for: id) != .manual,
                      !ConnectionDeletion.isUnderWay(id),
                      !self.isAlreadyAliveOrDialing(id: id, hub: hub) else {
                    self.inFlight.remove(id)
                    return
                }
                let latest = store.saved(id) ?? connection
                await self.dialQuietly(connection: latest, networkGen: gen, store: store, keys: keys,
                                       hub: hub, settings: settings, themes: themes, monitor: monitor)
            }
            return
        }

        guard !inFlight.contains(id), !isAlreadyAliveOrDialing(id: id, hub: hub) else { return }
        startQuietDial(connection: connection, store: store, keys: keys, hub: hub,
                       settings: settings, themes: themes, monitor: monitor)
    }

    // MARK: - App Lifecycle & Network Events

    func onBackground() {
        probeTask?.cancel()
        probeTask = nil
        batchBiometryTask?.cancel()
        batchBiometryTask = nil
        cancelAllRetries()
    }

    func onForeground(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                      keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                      themes: ThemeStore, monitor: AgentActivityMonitor) {
        biometryCancelledThisForeground = false
        batchBiometryTask?.cancel()
        batchBiometryTask = nil
        probeTask?.cancel()
        probeTask = nil
        pruneExpiredCooldowns()
        retainResolvedAccessCache()
        scheduleIfNeeded(connections: connections, store: store, keys: keys, keychain: keychain,
                         hub: hub, settings: settings, themes: themes, monitor: monitor)
    }

    func onNetworkChanged(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                          keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                          themes: ThemeStore, monitor: AgentActivityMonitor) {
        networkGen &+= 1
        dormantAtNetworkGen.removeAll()
        retryCounts.removeAll()
        let now = Date()
        var mutated = false
        for (key, record) in failureHistory {
            switch record.lastFailureClass {
            case .transient, .timeout:
                failureHistory.removeValue(forKey: key)
                mutated = true
            case .dns:
                if now.timeIntervalSince(record.lastFailureAt) >= Self.dnsNetworkRetryWindow {
                    failureHistory.removeValue(forKey: key)
                    mutated = true
                }
            case .refused, .auth, .hostKey, .config, .biometry:
                break
            }
        }
        if mutated {
            saveFailureHistory()
            failureHistoryVersion &+= 1
        }
        retainResolvedAccessCache()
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
        let now = Date()
        var mutated = false
        for (key, record) in failureHistory {
            if record.lastFailureClass == .transient || record.lastFailureClass == .timeout
                || (record.lastFailureClass == .biometry && record.cooldownUntil <= now) {
                failureHistory.removeValue(forKey: key)
                mutated = true
            }
        }
        if mutated {
            saveFailureHistory()
            failureHistoryVersion &+= 1
        }
        accessCache.removeAll()
        probeTask?.cancel()
        probeTask = nil
        batchBiometryTask?.cancel()
        batchBiometryTask = nil
        cancelAllRetries()
        scheduleIfNeeded(connections: connections, store: store, keys: keys, keychain: keychain,
                         hub: hub, settings: settings, themes: themes, monitor: monitor)
    }

    private func pruneExpiredCooldowns(now: Date = Date()) {
        var mutated = false
        for (key, record) in failureHistory where record.cooldownUntil <= now {
            failureHistory.removeValue(forKey: key)
            mutated = true
        }
        if mutated {
            saveFailureHistory()
            failureHistoryVersion &+= 1
        }
    }

    private func retainResolvedAccessCache() {
        accessCache = accessCache.filter {
            $0.value == .unlocked || $0.value == .biometryRequired
        }
    }

    // MARK: - Scheduling & Biometry Storm Guard

    func scheduleIfNeeded(connections: [ServerConnection], store: ConnectionStore, keys: SSHKeyStore,
                          keychain: KeychainService, hub: SessionHub, settings: AppSettings,
                          themes: ThemeStore, monitor: AgentActivityMonitor) {
        guard enabled else { return }
        guard UIApplication.shared.applicationState != .background else { return }
        guard ProtectedDataFlag.app.isAvailable else { return }

        pruneExpiredCooldowns()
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
                if access == .locked {
                    self.accessCache.removeValue(forKey: ref)
                } else {
                    self.accessCache[ref] = access
                }
            }
            self.probeTask = nil
            self.dispatchWarmSet(connections: store.connections, store: store, keys: keys, hub: hub,
                                 settings: settings, themes: themes, monitor: monitor)
        }
    }

    private func orderedCandidates(in connections: [ServerConnection],
                                   now: Date = Date()) -> [ServerConnection] {
        connections.filter { conn in
            guard conn.jumpHostOnly != true else { return false }
            guard conn.lastConnectedAt != nil || policy(for: conn.id) == .pinned else { return false }
            guard !pausedIds.contains(conn.id) else { return false }
            guard policy(for: conn.id) != .manual else { return false }
            guard !ConnectionDeletion.isUnderWay(conn.id) else { return false }
            guard !isBlockedByCircuitOrCooldown(conn, in: connections, now: now) else { return false }
            return true
        }.sorted { lhs, rhs in
            let lPinned = policy(for: lhs.id) == .pinned
            let rPinned = policy(for: rhs.id) == .pinned
            if lPinned != rPinned { return lPinned }
            return (lhs.lastConnectedAt ?? .distantPast) > (rhs.lastConnectedAt ?? .distantPast)
        }
    }

    private func uncachedRefs(in connections: [ServerConnection]) -> [String] {
        var seen = Set<String>()
        var refs: [String] = []
        let connById = Dictionary(uniqueKeysWithValues: connections.map { ($0.id, $0) })

        func appendIfNeeded(_ conn: ServerConnection) {
            if conn.sshKeyId == nil, let ref = conn.keychainRef {
                let cached = accessCache[ref]
                if cached == nil || cached == .locked {
                    if seen.insert(ref).inserted { refs.append(ref) }
                }
            }
        }

        for conn in orderedCandidates(in: connections).prefix(Self.maxWarmHosts * 2) {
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

        let plan = classifyWarmSet(connections: connections, store: store, keys: keys)
        let pendingUnlocked = plan.unlocked.filter {
            shouldStartDial(connection: $0, in: connections, hub: hub)
        }
        let pendingBiometry = plan.biometry.filter {
            shouldStartDial(connection: $0, in: connections, hub: hub)
        }

        var started = 0
        for conn in pendingUnlocked {
            startQuietDial(connection: conn, store: store, keys: keys, hub: hub,
                           settings: settings, themes: themes, monitor: monitor)
            started += 1
        }
        if started > 0 {
            Log.ssh.info("autoconnect: unlocked_selected=\(plan.unlocked.count, privacy: .public) started=\(started, privacy: .public)")
        }

        guard !pendingBiometry.isEmpty, !biometryCancelledThisForeground else { return }
        let gen = networkGen
        Task { @MainActor [weak self] in
            guard let self else { return }
            let authSuccess: Bool
            if let existing = self.batchBiometryTask {
                authSuccess = await existing.value
            } else {
                let reason = String(localized: "Authenticate to reconnect your SSH sessions")
                let task = Task<Bool, Never> {
                    await SSHService.shared.prepareBatchBiometry(reason: reason)
                }
                self.batchBiometryTask = task
                authSuccess = await task.value
                if self.batchBiometryTask == task { self.batchBiometryTask = nil }
            }
            guard authSuccess else {
                self.biometryCancelledThisForeground = true
                return
            }
            guard self.enabled,
                  UIApplication.shared.applicationState != .background,
                  ProtectedDataFlag.app.isAvailable,
                  self.networkGen == gen else { return }

            var bioStarted = 0
            for conn in pendingBiometry {
                let id = conn.id
                guard !self.pausedIds.contains(id),
                      self.policy(for: id) != .manual,
                      !ConnectionDeletion.isUnderWay(id),
                      self.shouldStartDial(connection: conn, in: store.connections, hub: hub) else { continue }
                self.startQuietDial(connection: conn, store: store, keys: keys, hub: hub,
                                    settings: settings, themes: themes, monitor: monitor)
                bioStarted += 1
            }
            if bioStarted > 0 {
                Log.ssh.info("autoconnect: biometry_batch_started=\(bioStarted, privacy: .public)")
            }
        }
    }

    private func shouldStartDial(connection: ServerConnection,
                                 in connections: [ServerConnection],
                                 hub: SessionHub) -> Bool {
        let id = connection.id
        if dormantAtNetworkGen[id] == networkGen { return false }
        if isBlockedByCircuitOrCooldown(connection, in: connections) { return false }
        if inFlight.contains(id) { return false }
        if retryTasks[id] != nil { return false }
        if isAlreadyAliveOrDialing(id: id, hub: hub) { return false }
        return true
    }

    private func startQuietDial(connection: ServerConnection, store: ConnectionStore,
                                keys: SSHKeyStore, hub: SessionHub, settings: AppSettings,
                                themes: ThemeStore, monitor: AgentActivityMonitor) {
        let id = connection.id
        inFlight.insert(id)
        let gen = networkGen
        Task { @MainActor [weak self] in
            guard let self else { return }
            await self.dialQuietly(connection: connection, networkGen: gen, store: store, keys: keys,
                                   hub: hub, settings: settings, themes: themes, monitor: monitor)
        }
    }

    /// Picks up to `maxWarmHosts` eligible hosts: all unlocked targets plus
    /// biometry-protected targets unlocked in a single shared batch prompt.
    func selectWarmSet(connections: [ServerConnection], store: ConnectionStore,
                       keys: SSHKeyStore) -> [ServerConnection] {
        let plan = classifyWarmSet(connections: connections, store: store, keys: keys)
        return plan.unlocked + plan.biometry
    }

    private func classifyWarmSet(connections: [ServerConnection], store: ConnectionStore,
                                 keys: SSHKeyStore) -> (unlocked: [ServerConnection], biometry: [ServerConnection]) {
        let keyById = Dictionary(uniqueKeysWithValues: keys.keys.map { ($0.id, $0) })
        let connById = Dictionary(uniqueKeysWithValues: connections.map { ($0.id, $0) })

        enum AuthClass {
            case unlocked
            case biometry
            case skip
        }

        func singleAuthClass(for target: ServerConnection) -> AuthClass {
            if store.secretMissing.contains(target.id) { return .skip }
            if target.authMethod == .key, let keyId = target.sshKeyId {
                guard let record = keyById[keyId], !record.missing else { return .skip }
                return record.requireBiometry ? .biometry : .unlocked
            }
            guard let ref = target.keychainRef else { return .skip }
            switch accessCache[ref] {
            case .unlocked:
                return .unlocked
            case .biometryRequired:
                return .biometry
            case .missing, .locked, nil:
                return .skip
            }
        }

        func effectiveAuthClass(for conn: ServerConnection) -> AuthClass {
            let targetClass = singleAuthClass(for: conn)
            if case .skip = targetClass { return .skip }
            if let via = conn.viaConnectionId {
                guard let jump = connById[via] else { return .skip }
                let jumpClass = singleAuthClass(for: jump)
                switch (jumpClass, targetClass) {
                case (.skip, _), (_, .skip):
                    return .skip
                case (.unlocked, .unlocked):
                    return .unlocked
                case (.biometry, _), (.unlocked, .biometry):
                    return .biometry
                }
            }
            return targetClass
        }

        let ordered = orderedCandidates(in: connections)
        var unlocked: [ServerConnection] = []
        var biometry: [ServerConnection] = []

        for conn in ordered {
            switch effectiveAuthClass(for: conn) {
            case .unlocked:
                unlocked.append(conn)
            case .biometry:
                if !biometryCancelledThisForeground {
                    biometry.append(conn)
                }
            case .skip:
                break
            }
            if unlocked.count + biometry.count >= Self.maxWarmHosts { break }
        }
        Log.ssh.info("autoconnect: ordered=\(ordered.count, privacy: .public) unlocked=\(unlocked.count, privacy: .public) biometry=\(biometry.count, privacy: .public)")
        return (unlocked, biometry)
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

    private func bucketKey(for conn: ServerConnection) -> String {
        if let via = conn.viaConnectionId {
            return "via:\(via.uuidString)"
        }
        return "host:\(conn.host.lowercased()):\(conn.port)"
    }

    private func jitteredDelay(baseSeconds: Double) -> Duration {
        let jitter = Double.random(in: 0.75...1.25)
        return .milliseconds(Int((baseSeconds * jitter * 1000).rounded()))
    }

    private func dialQuietly(connection: ServerConnection, networkGen gen: Int,
                             store: ConnectionStore, keys: SSHKeyStore, hub: SessionHub,
                             settings: AppSettings, themes: ThemeStore,
                             monitor: AgentActivityMonitor) async {
        let id = connection.id
        defer { inFlight.remove(id) }

        let bucket = bucketKey(for: connection)
        await acquireBucket(bucket)
        defer { releaseBucket(bucket) }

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
        guard !isBlockedByCircuitOrCooldown(latest, in: store.connections) else { return }
        let session = hub.prepare(latest)
        guard hub.visibleSession !== session else { return }

        let theme = themes.theme(id: settings.themeId)
        await hub.start(session, theme: theme, fontSize: settings.fontSize, fontName: settings.fontName,
                        cursorShape: settings.cursorShape, cursorColorId: settings.cursorColorId,
                        cursorBlink: settings.cursorBlink, quietAuto: true)

        if case .connected = session.viewModel.status {
            recordSuccess(for: id)
            monitor.trackWhenReady(connection: latest, session: session)
            HostCare.shared.tend(latest)
            return
        }

        let failureClass = session.lastFailureClass
            ?? (session.lastFailureBiometryCancelled
                ? .biometry
                : (session.lastFailureRetryable ? .transient : .config))
        let retryable = session.lastFailureRetryable
        if session.lastFailureBiometryCancelled || failureClass == .biometry {
            biometryCancelledThisForeground = true
        }
        await hub.retireQuietFailure(id)

        guard hub.visibleSession !== session else { return }

        if !retryable, failureClass != .biometry, let via = latest.viaConnectionId {
            for sibling in store.connections where sibling.viaConnectionId == via && sibling.id != id {
                cancelRetries(for: sibling.id)
                retryCounts.removeValue(forKey: sibling.id)
                dormantAtNetworkGen[sibling.id] = gen
            }
        }

        handleQuietFailure(connection: latest,
                           networkGen: gen,
                           failureClass: failureClass,
                           store: store,
                           keys: keys,
                           hub: hub,
                           settings: settings,
                           themes: themes,
                           monitor: monitor)
    }

    private func handleQuietFailure(connection latest: ServerConnection,
                                    networkGen gen: Int,
                                    failureClass: SessionFailureClass,
                                    store: ConnectionStore,
                                    keys: SSHKeyStore,
                                    hub: SessionHub,
                                    settings: AppSettings,
                                    themes: ThemeStore,
                                    monitor: AgentActivityMonitor) {
        let id = latest.id
        let now = Date()
        let fingerprint = latest.specFingerprint(in: store.connections)
        let canRetryInRound = enabled
            && UIApplication.shared.applicationState != .background
            && !pausedIds.contains(id)
            && policy(for: id) != .manual
            && !ConnectionDeletion.isUnderWay(id)
            && gen == networkGen

        switch failureClass {
        case .auth, .hostKey, .config:
            retryCounts.removeValue(forKey: id)
            recordFailure(id: id, fingerprint: fingerprint, failureClass: failureClass,
                          now: now, cooldownUntil: .distantFuture)

        case .dns, .refused:
            let attempt = retryCounts[id] ?? 0
            if attempt == 0 && canRetryInRound && validFailureRecord(for: latest, in: store.connections) == nil {
                retryCounts[id] = 1
                let delay = jitteredDelay(baseSeconds: Self.dnsRecheckDelaySeconds)
                scheduleRetryTask(id: id, delay: delay, connection: latest, networkGen: gen,
                                  store: store, keys: keys, hub: hub, settings: settings,
                                  themes: themes, monitor: monitor)
            } else {
                retryCounts.removeValue(forKey: id)
                recordFailure(id: id, fingerprint: fingerprint, failureClass: failureClass,
                              now: now, cooldownUntil: .distantFuture, consecutiveFailures: 2)
            }

        case .biometry:
            retryCounts.removeValue(forKey: id)
            recordFailure(id: id, fingerprint: fingerprint, failureClass: .biometry,
                          now: now, cooldownUntil: now.addingTimeInterval(Self.biometryCooldownSeconds))

        case .timeout, .transient:
            let attempt = retryCounts[id] ?? 0
            if attempt < Self.backoffBaseSeconds.count && canRetryInRound {
                retryCounts[id] = attempt + 1
                let delay = jitteredDelay(baseSeconds: Self.backoffBaseSeconds[attempt])
                scheduleRetryTask(id: id, delay: delay, connection: latest, networkGen: gen,
                                  store: store, keys: keys, hub: hub, settings: settings,
                                  themes: themes, monitor: monitor)
            } else {
                retryCounts.removeValue(forKey: id)
                let previous = validFailureRecord(for: latest, in: store.connections)
                let rounds = (previous.map(\.consecutiveFailures) ?? 0) + 1
                let tier = min(max(rounds - 1, 0), Self.transientCooldownSeconds.count - 1)
                let cooldown = Self.transientCooldownSeconds[tier]
                recordFailure(id: id, fingerprint: fingerprint, failureClass: failureClass,
                              now: now, cooldownUntil: now.addingTimeInterval(cooldown),
                              consecutiveFailures: rounds)
            }
        }
    }

    private func scheduleRetryTask(id: UUID,
                                   delay: Duration,
                                   connection latest: ServerConnection,
                                   networkGen gen: Int,
                                   store: ConnectionStore,
                                   keys: SSHKeyStore,
                                   hub: SessionHub,
                                   settings: AppSettings,
                                   themes: ThemeStore,
                                   monitor: AgentActivityMonitor) {
        retryTasks[id]?.cancel()
        retryTasks[id] = Task { @MainActor [weak self] in
            try? await Task.sleep(for: delay)
            guard let self, !Task.isCancelled else { return }
            self.retryTasks.removeValue(forKey: id)
            guard !self.inFlight.contains(id), self.networkGen == gen else { return }
            let refreshed = store.saved(id) ?? latest
            guard !self.isBlockedByCircuitOrCooldown(refreshed, in: store.connections) else { return }
            self.inFlight.insert(id)
            await self.dialQuietly(connection: refreshed, networkGen: gen, store: store, keys: keys,
                                   hub: hub, settings: settings, themes: themes, monitor: monitor)
        }
    }

    private func recordFailure(id: UUID,
                               fingerprint: String,
                               failureClass: SessionFailureClass,
                               now: Date,
                               cooldownUntil: Date,
                               consecutiveFailures: Int = 1) {
        let key = id.uuidString
        failureHistory[key] = FailureRecord(
            specFingerprint: fingerprint,
            consecutiveFailures: consecutiveFailures,
            lastFailureClass: failureClass,
            lastFailureAt: now,
            cooldownUntil: cooldownUntil
        )
        if failureHistory.count > Self.maxFailureHistoryEntries {
            let trimmed = failureHistory
                .sorted { $0.value.lastFailureAt > $1.value.lastFailureAt }
                .prefix(Self.maxFailureHistoryEntries)
            failureHistory = Dictionary(uniqueKeysWithValues: trimmed.map { ($0.key, $0.value) })
        }
        saveFailureHistory()
        failureHistoryVersion &+= 1
    }

    // MARK: - Concurrency Semaphores & Persistence Helpers

    private func acquireBucket(_ key: String) async {
        if !busyBuckets.contains(key) {
            busyBuckets.insert(key)
            return
        }
        await withCheckedContinuation { continuation in
            bucketWaiters[key, default: []].append(continuation)
        }
    }

    private func releaseBucket(_ key: String) {
        if var waiters = bucketWaiters[key], !waiters.isEmpty {
            let next = waiters.removeFirst()
            if waiters.isEmpty {
                bucketWaiters.removeValue(forKey: key)
            } else {
                bucketWaiters[key] = waiters
            }
            next.resume()
        } else {
            busyBuckets.remove(key)
        }
    }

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

    private func saveFailureHistory() {
        if failureHistory.isEmpty {
            defaults.removeObject(forKey: Self.failureHistoryKey)
        } else if let encoded = try? JSONEncoder().encode(failureHistory) {
            defaults.set(encoded, forKey: Self.failureHistoryKey)
        }
    }
}
