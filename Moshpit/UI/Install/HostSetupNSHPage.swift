import SwiftUI

/// Where a Host Setup screen's page lives: the core's machine
/// (``HostCare``, `crates/hostcare`), or in a DEBUG demo one answering from
/// a canned host (``HostSetupDemo``). The page reads its message from it
/// whenever it changes, and hands it what the person asks for.
@MainActor
protocol HostSetupSource: AnyObject {
    /// Open a page on `connection`'s host (and read the host); its id.
    func openSetup(_ connection: ServerConnection, testPane: String?) -> UInt64
    func closeSetup(_ page: UInt64)
    /// `{"op": "host-setup", …}` for `page` in the app's language. Read in
    /// a view's body, it is observed: it changes as the page does.
    func setupMessage(_ page: UInt64) -> String?
    /// What the page told the host (`{"ev": …}`).
    func setupEvent(_ page: UInt64, _ ev: String, agent: String?)
}

extension HostCare: HostSetupSource {}

/// Settings › Set up this host, drawn by NSH (`ui/src/host_setup.rs`): the
/// agent hooks and the push pairing on the connected host, each with the
/// proof that it works. Everything it says and does is the core's
/// (``HostSetupSource``); this page posts the message the core wrote and
/// passes on the buttons. Its header is the page's own: no navigation bar.
/// If its screen can't run, the sheet says so.
struct HostSetupPage: View {
    let connection: ServerConnection
    /// The tmux pane to fire the hook self-test into, when there is one.
    let testPane: String?
    var source: any HostSetupSource = HostCare.shared

    var body: some View {
        HostSetupNSHPage(connection: connection, testPane: testPane, source: source)
    }
}

struct HostSetupNSHPage: View {
    let connection: ServerConnection
    let testPane: String?
    let source: any HostSetupSource

    @Environment(\.dismiss) private var dismiss
    @State private var failed = false
    @State private var screen = HostSetupScreenModel()
    @State private var page: UInt64?
    @State private var quickSetupTask: Task<Void, Never>?

    var body: some View {
        if failed {
            NSHSheetFailed { failed = false }
        } else {
            let message = page.flatMap { source.setupMessage($0) }
            NSHPage(
                screen: .hostSetup,
                attach: { surface in
                    // Which host, first: the core's page knows only its facts.
                    _ = surface.post(HostSetupScreenModel.host(connection))
                    screen.attach(surface, current: message)
                },
                onMessage: handle,
                onFailure: { failed = true })
                .nshPage()
                .presentationDetents([.large])
                .presentationDragIndicator(.visible)
                .onAppear {
                    if page == nil { page = source.openSetup(connection, testPane: testPane) }
                    screen.update(message)
                }
                .onChange(of: message) { _, new in screen.update(new) }
                .onDisappear {
                    quickSetupTask?.cancel()
                    quickSetupTask = nil
                    if let page { source.closeSetup(page) }
                }
        }
    }

    /// What the screen tells the host: the page's buttons, to the core.
    private func handle(_ message: [String: Any]) {
        guard let ev = message["ev"] as? String else { return }
        if ev == "done" {
            quickSetupTask?.cancel()
            dismiss()
            return
        }
        guard let page else { return }
        if ev == "setup-all" {
            startQuickSetup(page: page)
            return
        }
        source.setupEvent(page, ev, agent: message["id"] as? String)
    }

    /// Runs one-tap setup and verification sequentially over the core's
    /// existing step events: install & test status scripts for detected agents,
    /// then pair & verify push notifications.
    private func startQuickSetup(page: UInt64) {
        quickSetupTask?.cancel()
        quickSetupTask = Task { @MainActor in
            guard let initial = SetupSnapshot.parse(source.setupMessage(page)) else { return }
            let detected = initial.agents.filter { $0.found == true && $0.status != "current" }
            let targetIds: [String] = detected.isEmpty
                ? (initial.hooks != "current" ? [initial.agent.id] : [])
                : detected.map(\.id)

            for agentId in targetIds {
                guard !Task.isCancelled else { return }
                if let now = SetupSnapshot.parse(source.setupMessage(page)), now.agent.id != agentId {
                    source.setupEvent(page, "agent", agent: agentId)
                    try? await Task.sleep(for: .milliseconds(100))
                }
                source.setupEvent(page, "install-hooks", agent: nil)
                guard let afterInstall = await waitUntilIdle(page: page),
                      afterInstall.error == nil, afterInstall.confirm == nil else { return }
                if afterInstall.hooks == "current", testPane != nil {
                    source.setupEvent(page, "prove-hooks", agent: nil)
                    _ = await waitUntilIdle(page: page)
                }
            }

            guard !Task.isCancelled,
                  let beforePair = SetupSnapshot.parse(source.setupMessage(page)),
                  beforePair.error == nil else { return }
            let canPair = beforePair.relayError == nil
                && (beforePair.facts?.missingForPush ?? []).isEmpty
            if canPair, beforePair.pairing != "current" {
                source.setupEvent(page, "pair", agent: nil)
                guard let afterPair = await waitUntilIdle(page: page),
                      afterPair.error == nil else { return }
                if afterPair.pairing == "current" {
                    source.setupEvent(page, "prove-push", agent: nil)
                    _ = await waitUntilIdle(page: page)
                }
            }
        }
    }

    /// Polls `source.setupMessage(page)` until the core leaves `idle` (or
    /// already started) and returns to `idle`, bounded at 30 s.
    private func waitUntilIdle(page: UInt64) async -> SetupSnapshot? {
        let deadline = ContinuousClock.now + .seconds(30)
        // Give the core one tick to enter Working/Proving before reading Idle.
        try? await Task.sleep(for: .milliseconds(150))
        while ContinuousClock.now < deadline {
            guard !Task.isCancelled else { return nil }
            if let snap = SetupSnapshot.parse(source.setupMessage(page)), snap.phase == "idle" {
                return snap
            }
            try? await Task.sleep(for: .milliseconds(150))
        }
        return SetupSnapshot.parse(source.setupMessage(page))
    }
}

/// Minimal decoded view of `{"op": "host-setup", …}` used by the one-tap
/// setup orchestrator.
private struct SetupSnapshot: Decodable {
    struct Agent: Decodable {
        let id: String
        let status: String
        let found: Bool?
    }
    struct Facts: Decodable {
        let missingForPush: [String]
    }
    let phase: String
    let error: String?
    let confirm: String?
    let hooks: String
    let pairing: String
    let relayError: String?
    let facts: Facts?
    let agent: Agent
    let agents: [Agent]

    static func parse(_ json: String?) -> SetupSnapshot? {
        guard let json, let data = json.data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(SetupSnapshot.self, from: data)
    }
}

/// What the NSH Set up this host page was last told, so a surface made
/// again (``NSHPage``'s third rule) starts from it.
@MainActor
final class HostSetupScreenModel {
    private(set) var message: String?
    private weak var surface: NSHSurface?

    func attach(_ surface: NSHSurface) {
        self.surface = surface
        if let message { surface.post(json: message) }
    }

    /// ``attach(_:)``, the model filled from `current` (the page's setup message as
    /// its body has it now) while it has none (B366): the screen starts from
    /// the page's state whether or not `onAppear` came first. A state the
    /// model has is newer (`onChange` keeps it) and stays.
    func attach(_ surface: NSHSurface, current message: String?) {
        if self.message == nil {
            self.surface = nil
            update(message)
        }
        attach(surface)
    }

    /// `{"op": "host", …}`: the connection the page sets up, by its name
    /// and where it reaches (`ui/src/host_setup.rs`'s `Subject`).
    static func host(_ connection: ServerConnection) -> [String: Any] {
        ["op": "host", "name": connection.displayName, "user": connection.username,
         "host": connection.host, "port": connection.port]
    }

    func update(_ message: String?) {
        guard let message, message != self.message else { return }
        self.message = message
        surface?.post(json: message)
    }
}
