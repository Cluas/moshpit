import MoshpitKit
import SwiftUI

/// Home command board. Saved hosts stay scannable offline; live hosts expand
/// into the tmux SESSIONS tree without changing the underlying SessionHub flow.
struct HomeView: View {
    @Environment(AppSettings.self) private var settings
    @Environment(ThemeStore.self) private var themes
    @Environment(AgentActivityMonitor.self) private var monitor
    @Environment(DeepLinkRouter.self) private var router
    /// The key records: a deleted connection's keychain item goes only once
    /// no key names it either (``ConnectionDeletion``).
    @Environment(SSHKeyStore.self) private var keyStore

    let store: ConnectionStore
    let hub: SessionHub
    let keychain: KeychainService

    #if DEBUG
    // A capture run names the screen it wants (see CaptureScreen); deriving the
    // initial value means the sheet is up from the first render rather than
    // depending on when a .task happens to fire.
    @State private var showSettings = CaptureScreen.requested.map { !CaptureScreen.onHome.contains($0) } ?? false
    @State private var showAddConnection = CaptureScreen.requested == .addConnection
    #else
    @State private var showSettings = false
    @State private var showAddConnection = false
    #endif
    @State private var editingConnection: ServerConnection?
    /// Host Setup opened directly from a live Home card or resumed once a
    /// Settings "connect first" host finishes handshaking.
    @State private var hostSetupTarget: HostSetupTarget?
    @State private var pendingHostSetupId: UUID?
    /// The "Jump hosts (N)" row's list.
    @State private var showJumpHosts = false
    /// Cards whose disconnect teardown is in flight — drives the per-card
    /// spinner and guards against double-taps during the ~2s channel flush.
    @State private var disconnectingIds: Set<UUID> = []
    /// The pages pushed on Home: a connection's terminal, or a host's
    /// sessions (§6.2) with the terminal its rows open on top of it.
    @State private var path: [HomeRoute] = []
    @State private var columnVisibility: NavigationSplitViewVisibility = .all
    @State private var splitIsPortrait = false
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    /// Sessions whose handshakes are in flight — a QUEUE, not a single slot:
    /// connecting a second host used to overwrite the first, leaving its
    /// host-key TOFU prompt unobserved → that handshake deadlocked silently.
    @State private var connecting: [SessionHub.ActiveSession] = []
    /// The modal card a connection card asked Home to draw — a rename, a
    /// name for something about to be created, a notice. The card presenter
    /// is an overlay sized to the view it hangs off, so it has to hang off
    /// the whole screen: a List row would clip it to the row.
    @State private var cardModal: ConnectionCard.Modal?
    @State private var cardModalText = ""
    /// Saved connection IDs already handled synchronously by `handleConnectionSaved`
    /// so `.onChange(of: store.connections)` doesn't double-trigger reconnects.
    @State private var handledSaveIds: Set<UUID> = []
    /// Deferred terminal push after closing the Add/Edit sheet cleanly so `NavigationStack`
    /// never pushes under a still-dismissing modal presentation.
    @State private var pendingOpenAfterForm: UUID? = nil

    /// The NSH list's model (``HomeNSHPage``), kept here so a page made
    /// again starts from it.
    @State private var nshModel = HomeNSHModel()
    /// The NSH list could not run: the page says so.
    @State private var nshFailed = false

    private struct HostSetupTarget: Identifiable {
        let id = UUID()
        let connection: ServerConnection
        let testPane: String?
    }

    private var theme: TerminalTheme {
        themes.theme(id: settings.themeId)
    }

    /// Connection `id`'s session while it is connected: what its Host Setup
    /// runs over.
    private func liveSession(_ id: UUID) -> SessionHub.ActiveSession? {
        guard let connection = store.connections.first(where: { $0.id == id }),
              let session = hub.session(for: connection),
              case .connected = session.viewModel.status else { return nil }
        return session
    }

    /// Dismisses every sheet presented over Home before a deep link navigates.
    private func dismissAllSheets() {
        showSettings = false
        showAddConnection = false
        editingConnection = nil
        showJumpHosts = false
        hostSetupTarget = nil
    }

    /// Lands on `id` from a deep link: closes obstructing sheets and respects
    /// the missing-secret guard before opening the terminal.
    private func landOnConnection(_ id: UUID) {
        dismissAllSheets()
        if let connection = store.connections.first(where: { $0.id == id }), needsSecret(connection) {
            editingConnection = connection
        } else {
            open(id)
        }
    }

    /// Opens Host Setup for `id` when its session is live.
    private func openHostSetup(_ id: UUID) {
        guard let connection = store.connections.first(where: { $0.id == id }),
              let session = liveSession(id) else { return }
        let testPane = session.tmuxControl?.snapshot.activePaneId
            ?? session.tmuxControl?.snapshot.panes.keys.sorted().first
        hostSetupTarget = HostSetupTarget(connection: connection, testPane: testPane)
    }

    /// The saved connections for Settings › Set up a host, in Home's order,
    /// each connected or not.
    private var settingsHosts: [SettingsHost] {
        store.connections.map { SettingsHost($0, live: liveSession($0.id) != nil) }
    }

    /// + on Home: adds a new connection. No free-tier cap — every feature is
    /// unlocked for everyone.
    private func handleAdd() {
        showAddConnection = true
    }

    /// Start (or resume) a connection in-place. Binds the session to `connecting`
    /// BEFORE start() so the host-key TOFU prompt — which fires mid-handshake
    /// through `viewModel.hostKeyPrompt` — has an observer and can be answered;
    /// otherwise the handshake deadlocks. The card reads `hub.session(for:)`
    /// to show its in-place spinner / sessions tree as state arrives.
    private func connect(_ connection: ServerConnection) {
        // Being deleted: its card is still here for a few seconds (B327).
        guard !ConnectionDeletion.isUnderWay(connection.id) else { return }
        let session = hub.prepare(connection)
        guard !connecting.contains(where: { $0.id == session.id }) else { return }
        connecting.append(session)
        Task {
            await hub.start(session, theme: theme, fontSize: settings.fontSize, fontName: settings.fontName,
                            cursorShape: settings.cursorShape, cursorColorId: settings.cursorColorId,
                            cursorBlink: settings.cursorBlink)
            // When-ready, not right-now: over mosh the control plane is wired
            // by a detached task after start() returns, so a one-shot read
            // here left the island blind on that transport.
            monitor.trackWhenReady(connection: connection, session: session)
            // The buttons the Host Setup sheet used to require, run silently:
            // refresh drifted scripts, mint/repair this device's pairing. Asks
            // (once) before ever touching a host that has no hooks.
            HostCare.shared.tend(connection)
            // Always dequeue once start() settles: a failed session stays in
            // `hub.sessions` as `Link::Dead` so Home's card displays its
            // non-destructive inline recovery path instead of tearing it down.
            connecting.removeAll { $0.id == session.id }
            if pendingHostSetupId == connection.id {
                pendingHostSetupId = nil
                if case .connected = session.viewModel.status {
                    openHostSetup(connection.id)
                }
            }
        }
    }

    var body: some View {
        layout
        // The window's appearance (R18): the one chosen in Settings.
        .background(WindowAppearance(style: settings.appearance.interfaceStyle))
        // `initial: true`: a cold launch from a tapped notification can file
        // the request before this view is on screen, and a plain `.onChange`
        // never reports the value it starts with — the tap opened Home.
        // The island's "+N more" (B661): Home itself, at "Needs you".
        .onChange(of: router.needsYouRequest) { _, _ in
            dismissAllSheets()
            path = []
            nshModel.revealNeedsYou()
        }
        .onChange(of: router.paneRequest, initial: true) { _, request in
            guard let id = Self.landing(request, saved: store.connections) else { return }
            // Only push if we're not already there — reassigning `path` to its
            // current value is a no-op for NavigationStack (this closure won't
            // re-run), which is exactly why TerminalScreen owns the pane
            // selection itself instead of relying on a fresh push here.
            // Deep link closes obstructing sheets, checks missing-secret guard,
            // and jumps straight into the terminal.
            Log.island.info("land: home opens terminal path=\(path.count, privacy: .public)")
            landOnConnection(id)
        }
        // A connection saved while its session runs or while retired/circuit-open:
        // adopt non-dial updates, and trigger immediate reconnect on external dial-spec changes.
        .onChange(of: store.connections) { oldSaved, saved in
            let oldById = Dictionary(uniqueKeysWithValues: oldSaved.map { ($0.id, $0) })
            for connection in saved {
                let id = connection.id
                let alreadyHandled = handledSaveIds.remove(id) != nil
                let prev = oldById[id]
                let fingerprint = connection.specFingerprint(in: saved)
                let dialChanged = prev.map {
                    $0.specFingerprint(in: oldSaved) != fingerprint
                } ?? false
                let selfManaged = hub.consumeSelfManagedSpecChange(for: id, fingerprint: fingerprint)
                if selfManaged {
                    if dialChanged {
                        AutoConnectCoordinator.shared.onSpecChanged(for: id)
                    }
                } else if !alreadyHandled && dialChanged {
                    AutoConnectCoordinator.shared.onSpecChanged(for: id)
                    if let active = hub.sessions[id] {
                        if active.connection.specFingerprint(in: saved) != fingerprint {
                            triggerReconnectAfterSpecChange(for: connection, in: saved)
                        }
                    } else {
                        triggerReconnectAfterSpecChange(for: connection, in: saved)
                    }
                } else if hub.sessions[id] != nil {
                    hub.adopt(connection)
                }
            }
            // A tap that came before the saved connections could be read
            // (B706: a launch before the first unlock, its stores reloaded
            // only as the app comes forward, and the tap's request often
            // first): it was left unclaimed, and the tap opened Home. It
            // lands now that its connection is known.
            if let id = Self.landing(router.paneRequest, saved: saved) {
                Log.island.info("land: the tapped connection is known now; home opens its terminal")
                landOnConnection(id)
            }
        }
        .alert(cardModal.map(\.title) ?? Text(verbatim: ""),
               isPresented: Binding(get: { cardModal != nil }, set: { if !$0 { cardModal = nil } }),
               presenting: cardModal) { modal in
            cardModalActions(modal)
        } message: { modal in
            modal.message
        }
        .appSheet(isPresented: $showSettings) {
            SettingsScreen(hosts: settingsHosts, session: liveSession, onConnect: { id in
                // Connect-then-setup from Settings: remember this one-shot
                // target so Host Setup opens automatically once connected.
                showSettings = false
                if let connection = store.connections.first(where: { $0.id == id }) {
                    if needsSecret(connection) {
                        editingConnection = connection
                    } else {
                        pendingHostSetupId = id
                        connect(connection)
                    }
                }
            })
        }
        .appSheet(isPresented: $showAddConnection, onDismiss: { openPendingAfterForm() }) {
            connectionForm(existing: nil)
        }
        .appSheet(item: $editingConnection, onDismiss: { openPendingAfterForm() }) { connection in
            connectionForm(existing: connection)
        }
        .appSheet(item: $hostSetupTarget) { target in
            HostSetupPage(connection: target.connection, testPane: target.testPane)
        }
        .appSheet(isPresented: $showJumpHosts) {
            JumpHostsSheet(store: store, form: { connectionForm(existing: $0) },
                           delete: { delete($0) })
        }
    }

    /// The add / edit form (``ConnectionFormNSHPage``).
    private func connectionForm(existing: ServerConnection?) -> some View {
        ConnectionFormNSHPage(store: store, keychain: keychain, existing: existing,
                              secretMissing: existing.map { store.secretMissing.contains($0.id) } ?? false,
                              onSavedAndConnect: { savedId in open(savedId) },
                              onSavedDetail: { oldFingerprint, savedId, credentialChanged, connectAfter in
                                  handleConnectionSaved(oldFingerprint: oldFingerprint,
                                                        savedId: savedId,
                                                        credentialChanged: credentialChanged,
                                                        connectAfter: connectAfter)
                              },
                              onDelete: { delete($0) }, releaseSecret: releaseSecret)
    }

    private func openPendingAfterForm() {
        guard let id = pendingOpenAfterForm else { return }
        pendingOpenAfterForm = nil
        open(id)
    }

    private func handleConnectionSaved(oldFingerprint: String?,
                                       savedId: UUID,
                                       credentialChanged: Bool,
                                       connectAfter: Bool) {
        let all = store.connections
        guard let updated = all.first(where: { $0.id == savedId }) else { return }
        let newFingerprint = updated.specFingerprint(in: all)
        let dialChanged = (oldFingerprint != nil && oldFingerprint != newFingerprint) || credentialChanged

        handledSaveIds.insert(savedId)
        for downstream in all where downstream.viaConnectionId == savedId {
            handledSaveIds.insert(downstream.id)
        }

        if connectAfter {
            AutoConnectCoordinator.shared.markActive(savedId)
            AutoConnectCoordinator.shared.onSpecChanged(for: savedId)
            let formPresented = showAddConnection || editingConnection != nil
            if formPresented {
                pendingOpenAfterForm = savedId
                if hub.sessions[savedId] != nil && (dialChanged || oldFingerprint == nil) {
                    replaceAndConnect(updated, openTerminal: false)
                }
                showAddConnection = false
                editingConnection = nil
            } else if hub.sessions[savedId] != nil && (dialChanged || oldFingerprint == nil) {
                replaceAndConnect(updated, openTerminal: true)
            } else {
                open(savedId)
            }
            return
        }

        guard dialChanged else { return }
        AutoConnectCoordinator.shared.onSpecChanged(for: savedId)

        if updated.jumpHostOnly != true {
            triggerReconnectAfterSpecChange(for: updated, in: all)
        }
        for downstream in all where downstream.viaConnectionId == savedId && downstream.jumpHostOnly != true {
            AutoConnectCoordinator.shared.onSpecChanged(for: downstream.id)
            triggerReconnectAfterSpecChange(for: downstream, in: all)
        }
    }

    private func triggerReconnectAfterSpecChange(for connection: ServerConnection,
                                                 in allConnections: [ServerConnection]) {
        guard connection.jumpHostOnly != true, !needsSecret(connection) else { return }
        if let existing = hub.sessions[connection.id] {
            let wasInteractive = !existing.quietAuto || hub.visibleSession === existing
            if wasInteractive {
                replaceAndConnect(connection, openTerminal: false)
            } else {
                let id = connection.id
                let store = store
                let keys = keyStore
                let keychain = keychain
                let hub = hub
                let settings = settings
                let themes = themes
                let monitor = monitor
                Task {
                    await hub.disconnect(id)
                    let latest = store.saved(id) ?? connection
                    AutoConnectCoordinator.shared.reconnectAfterEdit(
                        latest, connections: store.connections, store: store, keys: keys,
                        keychain: keychain, hub: hub, settings: settings, themes: themes, monitor: monitor)
                }
            }
        } else {
            AutoConnectCoordinator.shared.reconnectAfterEdit(
                connection, connections: allConnections, store: store, keys: keyStore,
                keychain: keychain, hub: hub, settings: settings, themes: themes, monitor: monitor)
        }
    }

    private func replaceAndConnect(_ connection: ServerConnection, openTerminal: Bool) {
        guard !ConnectionDeletion.isUnderWay(connection.id) else { return }
        let id = connection.id
        disconnectingIds.insert(id)
        Task {
            monitor.untrack(connectionId: id, keepWaitingCards: true)
            let session = await hub.replace(connection)
            disconnectingIds.remove(id)
            guard !connecting.contains(where: { $0.id == session.id }) else { return }
            connecting.append(session)
            if openTerminal {
                open(id)
            }
            await hub.start(session, theme: theme, fontSize: settings.fontSize, fontName: settings.fontName,
                            cursorShape: settings.cursorShape, cursorColorId: settings.cursorColorId,
                            cursorBlink: settings.cursorBlink)
            monitor.trackWhenReady(connection: connection, session: session)
            HostCare.shared.tend(connection)
            connecting.removeAll { $0.id == session.id }
            if pendingHostSetupId == id {
                pendingHostSetupId = nil
                if case .connected = session.viewModel.status {
                    openHostSetup(id)
                }
            }
        }
    }

    /// Connection `id` can't sign in from this device: its own password or
    /// pasted key isn't here (B782, a phone restored from a backup), and no
    /// session of it is connected. Its Connect opens Edit instead, the
    /// field saying whose secret is gone and taking the keyboard: a connect
    /// would only fail for it.
    private func needsSecret(_ connection: ServerConnection) -> Bool {
        store.secretMissing.contains(connection.id) && liveSession(connection.id) == nil
    }

    /// A save left connection `id`'s own keychain item `ref` named by
    /// nothing (it signs in with a managed key now, B325): drop it. While its
    /// session runs, only once that session has connected again as the
    /// connection was saved, or has ended (B329) — until then its
    /// reconnects read the item it started with. A session on the Swift
    /// path keeps it until the app ends. Either way the item is listed to
    /// drop first, so an app that ends before its session lets go drops it
    /// at the next launch, never offers it back as a key (B428).
    private func releaseSecret(_ id: UUID, _ ref: String) async {
        let release: () async -> Void = { [store, keyStore, keychain] in
            _ = store.releaseSecret(ref, keys: keyStore, keychain: keychain.storeHost)
        }
        if let active = hub.sessions[id] {
            switch active.viewModel.status {
            case .connecting, .connected, .reconnecting:
                store.holdSecret(ref)
                if !hub.releaseAfterReconnect(id, release) {
                    Log.store.info("connection save: its old item stays while its session runs; the next launch drops it")
                }
                return
            default:
                break
            }
        }
        await release()
    }

    /// Forget the connection's push pairing, tear down any live session, drop
    /// the keychain secret, then forget the connection (``ConnectionDeletion``)
    /// — so a deleted server leaves no secrets behind, and no send token the
    /// relay keeps being asked to mint. A pairing the phone can't forget
    /// stops the delete before anything is removed, and Home says so.
    private func delete(_ connection: ServerConnection) {
        AutoConnectCoordinator.shared.purge(for: connection.id)
        Task {
            do {
                try await ConnectionDeletion.delete(
                    connection, from: store, keys: keyStore, keychain: keychain.storeHost,
                    care: HostCare.shared,
                    tearDown: {
                        monitor.untrack(connectionId: connection.id)
                        await hub.disconnect(connection.id)
                    })
                // Its finish cards, now that it is no longer saved (B437).
                monitor.sweepDelivered()
            } catch {
                Log.push.error("delete \(connection.displayName, privacy: .public) stopped: \(error.localizedDescription, privacy: .public)")
                cardModal = ConnectionCard.Modal(kind: .notice(ConnectionCard.NoticeRequest(
                    title: "Couldn't delete the connection",
                    message: String(localized: "Its push pairing couldn't be removed from this phone, so the connection was kept. The diagnostics log has the reason."))))
            }
        }
    }

    /// The buttons (and the field) of the alert a row asked for: a rename
    /// or a name-before-create, or a notice. A name the multiplexer would
    /// not take as typed asks again, the reason as its message, the text
    /// kept.
    @ViewBuilder
    private func cardModalActions(_ modal: ConnectionCard.Modal) -> some View {
        switch modal.kind {
        case .input(let input):
            TextField(input.placeholder, text: $cardModalText)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("card-input-field")
                .onSubmit { submitCardInput(input) }
            Button("Cancel", role: .cancel) { cardModal = nil }
            // No preferred action: iOS 26 fills it with its own blue that
            // the accent can't reach (the accent's words on a blue capsule),
            // as NSHTextPrompt's alerts leave it; Return submits instead.
            Button(input.confirmLabel) { submitCardInput(input) }
        case .notice:
            Button("OK") { cardModal = nil }
        }
    }

    /// The input alert's confirm (its button, or Return in its field): a
    /// name the multiplexer would not take as typed asks again, the reason
    /// as its message, the text kept.
    private func submitCardInput(_ input: ConnectionCard.InputRequest) {
        let typed = cardModalText
        cardModal = nil
        if let refusal = input.refuses?(typed) {
            var again = input
            again.message = Text(refusal)
            again.initialText = typed
            // Once this alert has gone: one alert at a time.
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(400))
                cardModalText = typed
                cardModal = ConnectionCard.Modal(kind: .input(again))
            }
            return
        }
        input.apply(typed)
    }

    // MARK: Layouts

    /// Its own property, not inline in `body`: the modal chain below is long,
    /// and an `if` at its root was one expression too many for the type
    /// checker.
    @ViewBuilder private var layout: some View {
        if usesSplitLayout { splitLayout } else { stackLayout }
    }

    /// iPad at regular width: the connection list and the terminal side by
    /// side. An iPhone — including a Max in landscape, which is also regular
    /// — keeps the stack: a landscape phone is for a wider terminal, not a
    /// sidebar, and swapping hierarchies on every rotation would re-host the
    /// terminal each time.
    private var usesSplitLayout: Bool {
        UIDevice.current.userInterfaceIdiom == .pad && horizontalSizeClass == .regular
    }

    /// The phone: Home pushes the terminal.
    private var stackLayout: some View {
        NavigationStack(path: $path) {
            homeList
            .navigationDestination(for: HomeRoute.self) { route in
                switch route {
                case .sessions(let id):
                    sessionsPage(id)
                case .terminal(let id):
                    terminalPage(id)
                }
            }
        }
    }

    /// A host's sessions page (``SessionsNSHPage``), on the phone's stack
    /// or in the iPad's detail column.
    @ViewBuilder
    private func sessionsPage(_ id: UUID) -> some View {
        if store.connections.contains(where: { $0.id == id }) {
            SessionsNSHPage(connectionId: id, store: store, hub: hub,
                            model: nshModel, actions: nshActions,
                            onLeave: usesSplitLayout ? { leaveSessions() } : nil)
                .id(id)
        }
    }

    /// The connection a tap's request opens: its own, once the saved
    /// connections include it; nil before (B706: the request waits, and
    /// lands when they do).
    nonisolated static func landing(_ request: DeepLinkRouter.PaneRequest?,
                                    saved: [ServerConnection]) -> UUID? {
        guard let request, saved.contains(where: { $0.id == request.connectionId }) else { return nil }
        return request.connectionId
    }

    /// A connection's terminal pushed on the phone's stack.
    @ViewBuilder
    private func terminalPage(_ id: UUID) -> some View {
        if let connection = store.connections.first(where: { $0.id == id }) {
            // No pane target passed here — TerminalScreen reads the
            // deep-link pane straight from `router.paneRequest` itself
            // (see its own `.onChange`), which also lets it react to a
            // SECOND request naming a different pane on this same
            // connection while already on screen, when this push is a
            // no-op (`path` unchanged) and this closure never re-runs.
            // Plain push, not `.navigationTransition(.zoom)`: the zoom
            // transition installs its own drag-to-dismiss on the pushed
            // view, and a downward swipe in the terminal — a scroll —
            // popped the whole screen (iOS 26.2 simulator, 2026-09-11).
            // SwiftUI has no way to veto that gesture, so the terminal
            // keeps the standard push.
            //
            // `.id(id)` for the same reason the iPad detail below has
            // one: replacing `[A]` with `[B]` — a notification for
            // host B tapped while A's terminal is up — re-renders the
            // destination in place, so without it the screen kept A's
            // `@State` (its `active` session; `.task` never re-ran) under
            // B's `connection`, claimed B's pane request and selected
            // B's pane id on A's tmux. Pane ids like `%5` exist on
            // every host, so that "worked" — on the wrong machine.
            TerminalScreen(connection: connection, hub: hub)
                .id(id)
        }
    }

    /// The iPad: Home is the sidebar, the terminal the detail. `path` is the
    /// one source of truth for both layouts, so an open terminal survives the
    /// layout changing under it (a Split View resize) — the session lives in
    /// the hub and re-hosting is idempotent.
    private var splitLayout: some View {
        NavigationSplitView(columnVisibility: $columnVisibility) {
            homeList
                // Wider than the stock sidebar: a card carries a name, a
                // transport chip and a user@host, and at 320pt the host wraps.
                .navigationSplitViewColumnWidth(min: 320, ideal: 380, max: 480)
        } detail: {
            detailColumn
                // Beside the sidebar, not under it (B843): iOS 26's sidebar
                // floats over this column as a leading safe-area inset, and
                // the pages NSH draws ignored it.
                .environment(\.nshKeepsSideInsets, true)
        }
        .onGeometryChange(for: Bool.self) { $0.size.width < $0.size.height } action: {
            splitIsPortrait = $0
        }
    }

    /// The split view's detail: a host's sessions, its terminal, or the
    /// placeholder.
    @ViewBuilder
    private var detailColumn: some View {
        // A host deleted from the sidebar takes its page with it, as a
        // terminal's does: the placeholder shows.
        if case .sessions(let id)? = path.last, store.connections.contains(where: { $0.id == id }) {
            sessionsPage(id)
        } else if case .terminal(let id)? = path.last,
           let connection = store.connections.first(where: { $0.id == id }) {
            TerminalScreen(connection: connection, hub: hub,
                           onLeave: { leaveTerminal() },
                           onToggleSidebar: { toggleSidebar() })
                // A different host is a different screen: without this the
                // struct is reused and keeps the first host's state.
                .id(id)
        } else {
            ContentUnavailableView {
                Label("No Terminal Open", systemImage: "terminal")
            } description: {
                Text("Pick a host from the sidebar, or add one with ⌘N.")
            }
            .background { HomeStage() }
        }
    }

    /// The connection list with its title and toolbar (``HomeNSHPage``) —
    /// the root of the stack on a phone, the sidebar on an iPad. One that
    /// can't run says so (``NSHPageFailed``).
    private var homeList: some View {
        Group {
            if nshFailed {
                NSHPageFailed { nshFailed = false }
            } else {
                HomeNSHPage(store: store, hub: hub, disconnecting: disconnectingIds, sidebar: usesSplitLayout,
                            model: nshModel, actions: nshActions, onFailure: { nshFailed = true })
                    .background { HomeStage() }
            }
        }
        #if DEBUG
        .task { await connectSeeded() }
        #endif
        .task {
            guard !suppressAutoConnect else { return }
            RustCore.shared.onNetworkChanged = {
                guard !suppressAutoConnect else { return }
                AutoConnectCoordinator.shared.onNetworkChanged(
                    connections: store.connections, store: store, keys: keyStore,
                    keychain: keychain, hub: hub, settings: settings,
                    themes: themes, monitor: monitor)
            }
            scheduleWarmAutoConnect()
        }
        .onChange(of: store.connections) { _, _ in scheduleWarmAutoConnect() }
        .onChange(of: AutoConnectCoordinator.shared.revision) { _, _ in scheduleWarmAutoConnect() }
    }

    private var suppressAutoConnect: Bool {
        #if DEBUG
        if HomeSeed.store != nil || !HomeSeed.autoConnect.isEmpty || CaptureScreen.requested != nil {
            return true
        }
        #endif
        return false
    }

    private func scheduleWarmAutoConnect() {
        guard !suppressAutoConnect else { return }
        AutoConnectCoordinator.shared.scheduleIfNeeded(
            connections: store.connections, store: store, keys: keyStore,
            keychain: keychain, hub: hub, settings: settings,
            themes: themes, monitor: monitor)
    }

    #if DEBUG
    /// `-MOSHPIT_SEED_HOME_FIXTURE`'s connections that ask to, connected as
    /// a tap on their heads would, once a launch (``HomeSeed``).
    private func connectSeeded() async {
        guard !HomeView.seededConnected else { return }
        HomeView.seededConnected = true
        await HomeSeed.prepare()
        for connection in HomeSeed.autoConnect where hub.session(for: connection) == nil {
            connect(connection)
        }
    }

    private static var seededConnected = false
    #endif

    /// What the NSH list's connection-level asks do.
    private var nshActions: HomeNSHActions {
        let find = { (id: UUID) in store.connections.first { $0.id == id } }
        return HomeNSHActions(
            settings: { showSettings = true },
            add: { handleAdd() },
            toggleSidebar: { toggleSidebar() },
            jumpHosts: { showJumpHosts = true },
            connect: { id in
                guard let connection = find(id) else { return }
                if needsSecret(connection) {
                    editingConnection = connection
                } else {
                    AutoConnectCoordinator.shared.markActive(connection.id)
                    hub.promoteToInteractive(connection.id)
                    if connection.multiplexer == .none {
                        // Plain single-shell host has no workspace list: enter terminal directly.
                        open(connection.id)
                    } else {
                        // tmux / herdr host: connect in-place on Home so its workspaces and
                        // agent list expand under the host header.
                        connect(connection)
                    }
                }
            },
            enter: { id in
                if let connection = find(id), needsSecret(connection) {
                    editingConnection = connection
                } else {
                    open(id)
                }
            },
            sessions: { id in openSessions(id) },
            edit: { id in editingConnection = find(id) },
            delete: { id in if let connection = find(id) { delete(connection) } },
            disconnect: { id in if let connection = find(id) { disconnect(connection) } },
            retryAttach: { id in if let connection = find(id) { retryAttach(connection) } },
            hostSetup: { id in openHostSetup(id) },
            openPlainShell: { id in if let connection = find(id) { openPlainShell(connection) } },
            dismissDead: { id in dismissDead(id) },
            openIosSettings: {
                if let url = URL(string: UIApplication.openSettingsURLString) {
                    UIApplication.shared.open(url)
                }
            },
            refreshAll: { refreshAllLive() },
            consentGrant: { id in
                if let connection = find(id) { HostCare.shared.grantConsent(connection) }
            },
            consentDismiss: { _ in HostCare.shared.dismissConsent() },
            consentDecline: { id in
                if let connection = find(id) { HostCare.shared.decline(connection) }
            },
            present: { modal in
                cardModalText = modal.initialText
                cardModal = modal
            })
    }

    /// Show a connection's terminal: a push on the phone, the detail column
    /// on the iPad. Reassigning `path` to its current value is a no-op for
    /// NavigationStack, so the check is only for clarity.
    private func open(_ id: UUID) {
        if path.last == .sessions(id) {
            path.append(.terminal(id))
        } else if path != [.terminal(id)] {
            path = [.terminal(id)]
        }
        // In portrait the sidebar overlays the terminal; get out of its way.
        if usesSplitLayout && splitIsPortrait { columnVisibility = .detailOnly }
    }

    /// A host's sessions page: pushed on the phone, the detail column on the
    /// iPad (out of the sidebar's way in portrait, as a terminal is).
    private func openSessions(_ id: UUID) {
        path = [.sessions(id)]
        if usesSplitLayout && splitIsPortrait { columnVisibility = .detailOnly }
    }

    /// Back/⌘W from the detail: drop the terminal and bring the list back —
    /// in portrait the sidebar was tucked away on open, and a placeholder
    /// with no way to the hosts is not "home".
    private func leaveTerminal() {
        withAnimation {
            // Back to the host's sessions page the terminal was opened from;
            // else nothing is pushed.
            if case .terminal? = path.last { path.removeLast() }
            switch path.last {
            case .sessions?: break
            default: path = []
            }
            columnVisibility = .all
        }
    }

    /// Back from a host's sessions page in the iPad's detail column: the
    /// placeholder, and the list back (in portrait it was tucked away when
    /// the page opened). B554: there was nothing to pop, and back did
    /// nothing.
    private func leaveSessions() {
        withAnimation {
            path = []
            columnVisibility = .all
        }
    }

    private func toggleSidebar() {
        withAnimation {
            columnVisibility = columnVisibility == .detailOnly ? .all : .detailOnly
        }
    }

    /// Teardown flushes the control channel for up to ~2s — without feedback
    /// the button reads as broken and invites a second tap, so the card shows
    /// a spinner for the duration and ignores repeats.
    private func disconnect(_ connection: ServerConnection) {
        guard !disconnectingIds.contains(connection.id) else { return }
        disconnectingIds.insert(connection.id)
        AutoConnectCoordinator.shared.markPaused(connection.id)
        Haptics.tap()
        Task {
            // The agents there are still waiting: their cards stay up.
            monitor.untrack(connectionId: connection.id, keepWaitingCards: true)
            await hub.disconnect(connection.id)
            disconnectingIds.remove(connection.id)
        }
    }

    /// Same teardown as `disconnect`, chained straight into a fresh connect()
    /// — a stalled tmux attach leaves SSH `.connected`, so a plain retry
    /// (onConnect alone) would no-op.
    private func retryAttach(_ connection: ServerConnection) {
        guard !disconnectingIds.contains(connection.id) else { return }
        disconnectingIds.insert(connection.id)
        Haptics.tap()
        Task {
            monitor.untrack(connectionId: connection.id, keepWaitingCards: true)
            await hub.disconnect(connection.id)
            disconnectingIds.remove(connection.id)
            connect(connection)
        }
    }

    /// Escape hatch when a tmux attach stalls: tears down the stalled session
    /// and starts a one-off plain-shell session without mutating the saved
    /// connection's multiplexer preference.
    private func openPlainShell(_ connection: ServerConnection) {
        guard !disconnectingIds.contains(connection.id) else { return }
        disconnectingIds.insert(connection.id)
        Haptics.tap()
        Task {
            monitor.untrack(connectionId: connection.id, keepWaitingCards: true)
            var plain = connection
            plain.multiplexer = .none
            let session = await hub.replace(plain)
            disconnectingIds.remove(connection.id)
            connecting.append(session)
            await hub.start(session, theme: theme, fontSize: settings.fontSize, fontName: settings.fontName,
                            cursorShape: settings.cursorShape, cursorColorId: settings.cursorColorId,
                            cursorBlink: settings.cursorBlink)
            connecting.removeAll { $0.id == session.id }
            if case .connected = session.viewModel.status {
                open(connection.id)
            }
        }
    }

    /// Clears a dead/failed card back to SAVED on explicit user request without
    /// writing a permanent pause (pull-to-refresh or network changes wake it again).
    private func dismissDead(_ id: UUID) {
        AutoConnectCoordinator.shared.markDormantForCurrentGen(id)
        Haptics.tap()
        Task {
            monitor.untrack(connectionId: id, keepWaitingCards: true)
            await hub.disconnect(id)
        }
    }

    /// Pull-to-refresh on Home: refreshes every live multiplexer control plane
    /// and re-probes any dormant auto-connect hosts.
    private func refreshAllLive() {
        Haptics.tap()
        if !suppressAutoConnect {
            AutoConnectCoordinator.shared.refreshDormant(
                connections: store.connections, store: store, keys: keyStore,
                keychain: keychain, hub: hub, settings: settings,
                themes: themes, monitor: monitor)
        }
        for connection in store.connections {
            guard let session = liveSession(connection.id) else { continue }
            if let tmux = session.tmuxControl, !tmux.isRefreshing {
                tmux.refresh()
            } else if let herdr = session.herdrControl, !herdr.isRefreshing {
                herdr.refresh()
            }
        }
    }

}

/// Version line closing the connections list. Prefers the
/// `MoshpitBuildStamp` written by scripts/release/build-ipa.sh (git SHA + time, "+"
/// marking uncommitted changes) so a sideloaded build can say exactly what
/// it is; store builds fall back to version (build).
enum HomeFooter {
    static var line: String {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "?"
        if let stamp = info?["MoshpitBuildStamp"] as? String, !stamp.isEmpty {
            return "v\(version) · \(stamp)"
        }
        let build = info?["CFBundleVersion"] as? String ?? "?"
        return "v\(version) (\(build))"
    }
}

/// What the home list stands on: the theme's screen colour under the signal
/// grid. Forms stay flat; this is the front door.
struct HomeStage: View {
    var body: some View {
        ZStack {
            Ink.screenBG
            SignalGrid()
                .stroke(Ink.terminalGrid, lineWidth: 0.6)
        }
        .ignoresSafeArea()
    }
}

// MARK: - What a list row asks Home to show

/// What Home's rows ask it to draw over the screen (``HomeNSHActions``'s
/// `present`, ``HomeTreeDialogs``): a modal card, and a worktree about to be
/// removed. The SwiftUI card these came from is gone (D8).
enum ConnectionCard {
    /// The system's alert Home presents on a row's behalf.
    struct Modal: Identifiable {
        enum Kind {
            case input(InputRequest)
            case notice(NoticeRequest)
        }
        let id = UUID()
        let kind: Kind
        /// What the input's field starts with — the current name for a
        /// rename, nothing for a name-before-create or a notice.
        var initialText: String {
            if case .input(let input) = kind { return input.initialText }
            return ""
        }

        var title: Text {
            switch kind {
            case .input(let input): Text(input.title)
            case .notice(let notice): Text(notice.title)
            }
        }

        var message: Text {
            switch kind {
            case .input(let input): input.message ?? Text(verbatim: "")
            case .notice(let notice): Text(notice.message)
            }
        }
    }

    /// A one-field prompt: rename, or name the thing about to be created.
    /// `apply` closes over the concrete controller so Home can run it.
    struct InputRequest {
        var title: LocalizedStringKey
        var message: Text?
        var placeholder: LocalizedStringKey
        var initialText = ""
        var confirmLabel: LocalizedStringKey
        /// Why what was typed won't be applied, or nil (see
        /// ``MultiplexerName/refusal(_:)``): it asks again with the reason
        /// as its message.
        var refuses: ((String) -> String?)?
        let apply: (String) -> Void
    }

    struct NoticeRequest {
        var title: LocalizedStringKey
        var message: String
    }

    struct WorktreeTarget: Identifiable {
        let id = UUID()
        let sessionName: String
        let repo: String
        let remove: (Bool) async -> RustHerdrController.WorktreeRemoval
    }
}

/// A page Home pushes: a connection's terminal, or a host's sessions
/// (§6.2), whose rows open the terminal on top of it.
enum HomeRoute: Hashable {
    case terminal(UUID)
    case sessions(UUID)
}
