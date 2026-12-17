import SwiftUI
import UIKit

/// What the multiplexer tree's asks do — open a window or a pane, refresh,
/// a new session, window, pane or agent task, a rename, a kill (asked
/// first), a worktree's removal — run against the session's multiplexer,
/// with their confirmations and cards. Home's page
/// (``HomeNSHPage``) and a host's sessions page (``SessionsNSHPage``) send
/// the same intents (``HomeIntent``), and both hand them here.
@MainActor
struct HomeTreeActions {
    let store: ConnectionStore
    let hub: SessionHub
    let actions: HomeNSHActions
    /// A kill waiting on its confirmation: the page shows the dialog.
    let confirmKill: (HomeKillTarget) -> Void
    /// A worktree's removal waiting on its confirmation.
    let removeWorktree: (ConnectionCard.WorktreeTarget) -> Void
    /// A new agent task's sheet to show.
    let startAgentTask: (HomeAgentTaskTarget) -> Void

    /// The session of connection `id`, and its multiplexer's control plane.
    func control(_ id: UUID) -> (any MultiplexerControlling)? {
        guard let connection = store.connections.first(where: { $0.id == id }),
              let active = hub.session(for: connection) else { return nil }
        return active.tmuxControl ?? active.herdrControl
    }

    /// The record's cards with their sessions' trees as the controllers
    /// have them now: what the rows' long-press menus are built from
    /// (``HomeNSHMenus``). Compared whole, so a change the record doesn't
    /// carry (a window's own active pane) builds them again too.
    func rows(of record: HomeRecord) -> [HomeNSHMenus.Row] {
        record.cards.map { card in
            HomeNSHMenus.Row(id: card.id, link: card.link, tree: control(card.id).map { control in
                let snapshot = control.snapshot
                return HomeNSHMenus.Tree(
                    mux: control.multiplexer, snapshot: snapshot,
                    worktrees: Set(snapshot.sessions.keys.filter { control.worktreeRepo(for: $0) != nil }))
            })
        }
    }

    /// Does `intent` if it is one of the tree's, and says whether it was.
    func perform(_ intent: HomeIntent) -> Bool {
        switch intent {
        case .window(let id, let window):
            guard let control = control(id) else { return true }
            Haptics.select()
            control.selectWindow(window)
            actions.enter(id)
        case .pane(let id, let pane):
            guard let control = control(id) else { return true }
            Haptics.select()
            control.selectPane(pane)
            actions.enter(id)
        case .refresh(let id):
            guard let control = control(id), !control.isRefreshing else { return true }
            Haptics.tap()
            control.refresh()
        case .newSession(let id):
            guard let control = control(id) else { return true }
            Haptics.tap()
            actions.present(HomeNSHActions.create(noun: control.multiplexer.words.session) {
                control.newSession(named: $0)
            })
        case .newAgentTask(let id):
            Haptics.tap()
            guard let herdr = control(id) as? RustHerdrController else { return true }
            startAgentTask(HomeAgentTaskTarget(
                initialRepos: herdr.openRepoGuesses,
                load: { await (repos: herdr.gitRepos(), agents: herdr.agentNames()) },
                start: { request in await herdr.startAgentTask(request) }))
        case .restartServer(let id):
            guard let herdr = control(id) as? RustHerdrController else { return true }
            Task { await herdr.restartServer() }
        case .renameSession(let id, let session):
            guard let control = control(id),
                  let info = control.snapshot.sessions[session] else { return true }
            actions.present(HomeNSHActions.rename(
                title: String(localized: "Rename \(control.multiplexer.words.session)"),
                currentName: info.name) { control.renameSession(session, to: $0) })
        case .killSession(let id, let session):
            guard let control = control(id),
                  let info = control.snapshot.sessions[session] else { return true }
            let vocab = control.multiplexer.words
            let sessionWindows = control.snapshot.windows.values.filter { $0.sessionId == session }
            let windowIds = Set(sessionWindows.map(\.id))
            let paneCount = control.snapshot.panes.values.filter { windowIds.contains($0.windowId) }.count
            let sessionName = control.snapshot.sessionDisplayName(info)
            confirmKill(HomeKillTarget(
                label: String(localized: "\(vocab.kill) \(vocab.session)"),
                confirmTitle: String(localized: "\(vocab.kill) “\(sessionName)”?"),
                message: String(localized: "Everything running in this \(vocab.sessionLower) stops immediately."),
                context: Self.windowPaneSummary(windows: sessionWindows.count, panes: paneCount),
                symbol: "xmark.octagon.fill"
            ) { control.killSession(session) })
        case .newWindow(let id, let session):
            guard let control = control(id) else { return true }
            actions.present(HomeNSHActions.create(noun: control.multiplexer.words.window) {
                control.newWindow(inSession: session, named: $0)
            })
        case .removeWorktree(let id, let session):
            guard let herdr = control(id) as? RustHerdrController,
                  let info = herdr.snapshot.sessions[session],
                  let repo = herdr.worktreeRepo(for: session) else { return true }
            removeWorktree(ConnectionCard.WorktreeTarget(
                sessionName: info.name, repo: repo,
                remove: { force in await herdr.removeWorktree(sessionId: session, force: force) }))
        case .renameWindow(let id, let window):
            guard let control = control(id), let info = control.snapshot.windows[window] else { return true }
            actions.present(HomeNSHActions.rename(
                title: String(localized: "Rename \(control.multiplexer.words.window)"),
                currentName: info.name) { control.renameWindow(window, to: $0) })
        case .killWindow(let id, let window):
            guard let control = control(id), let info = control.snapshot.windows[window] else { return true }
            let vocab = control.multiplexer.words
            let paneCount = max(
                info.paneCount,
                control.snapshot.panes.values.filter { $0.windowId == window }.count)
            confirmKill(HomeKillTarget(
                label: String(localized: "\(vocab.kill) \(vocab.window)"),
                confirmTitle: String(localized: "\(vocab.kill) “\(info.displayTitle(vocab))”?"),
                message: String(localized: "Everything running inside this \(vocab.windowLower) stops immediately."),
                context: paneCount == 1 ? String(localized: "1 pane") : String(localized: "\(paneCount) panes"),
                symbol: "xmark.circle.fill"
            ) { control.killWindow(window) })
        case .newPane(let id, let window):
            guard let control = control(id) else { return true }
            Haptics.tap()
            control.newPane(inWindow: window)
        case .killPane(let id, let pane):
            guard let control = control(id), let info = control.snapshot.panes[pane] else { return true }
            let vocab = control.multiplexer.words
            let herdr = control.multiplexer == .herdr
            let window = control.snapshot.windows[info.windowId]
            let session = window.flatMap { control.snapshot.sessions[$0.sessionId] }
            let readable = Self.readablePaneTitle(info: info, window: window, session: session, herdr: herdr)
            let confirmTitle = readable.map { String(localized: "\(vocab.kill) “\($0)”?") }
                ?? String(localized: "\(vocab.kill) pane \(info.index)?")
            confirmKill(HomeKillTarget(
                label: String(localized: "\(vocab.kill) \(String(localized: "Pane"))"),
                confirmTitle: confirmTitle,
                message: String(localized: "What runs in this pane stops immediately."),
                context: Self.paneContext(info: info, window: window, vocab: vocab, readableTitle: readable),
                symbol: "xmark.circle.fill"
            ) { control.killPane(pane) })
        default:
            return false
        }
        return true
    }
    private static func readablePaneTitle(info: PaneInfo,
                                          window: WindowInfo?,
                                          session: SessionInfo?,
                                          herdr: Bool) -> String? {
        if let window, window.paneCount <= 1,
           !window.name.isEmpty, window.name != String(window.index),
           !isGenericShellName(window.name) {
            return window.name
        }
        if herdr, let session, !session.name.isEmpty, session.name != "~" {
            return session.name
        }
        let cmd = info.displayCommand.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cmd.isEmpty { return cmd }
        if let folder = folderName(from: info.path) { return folder }
        return nil
    }

    private static func paneContext(info: PaneInfo,
                                    window: WindowInfo?,
                                    vocab: MultiplexerWords,
                                    readableTitle: String?) -> String? {
        var parts: [String] = []
        let cmd = info.displayCommand.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cmd.isEmpty && cmd != readableTitle {
            parts.append(cmd)
        }
        if let short = abbreviateHomePath(info.path), !short.isEmpty {
            parts.append(short)
        }
        if let window, window.paneCount > 1 {
            let winTitle = window.displayTitle(vocab)
            if winTitle != readableTitle {
                parts.append(winTitle)
            }
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private static func windowPaneSummary(windows: Int, panes: Int) -> String? {
        guard windows > 0 || panes > 0 else { return nil }
        return "\(windows)w · \(panes)p"
    }

    private static func abbreviateHomePath(_ path: String?) -> String? {
        guard let path, !path.isEmpty else { return nil }
        let parts = path.split(separator: "/", omittingEmptySubsequences: true)
        if parts.count >= 2 && (parts[0] == "Users" || parts[0] == "home") {
            let rest = parts.dropFirst(2)
            return rest.isEmpty ? "~" : "~/" + rest.joined(separator: "/")
        }
        if parts.count == 1 && parts[0] == "root" {
            return "~"
        }
        return path
    }

    private static func folderName(from path: String?) -> String? {
        guard let short = abbreviateHomePath(path) else { return nil }
        let last = short.split(separator: "/").last.map(String.init)
        guard let last, !last.isEmpty, last != "~" else { return nil }
        return last
    }

    private static func isGenericShellName(_ name: String) -> Bool {
        let lower = name.lowercased()
        return ["bash", "zsh", "sh", "fish", "nu", "tmux"].contains(lower)
    }
}

/// The tree's confirmations and sheets, on whichever page asked: a kill's
/// dialog, a worktree's removal, a new agent task.
///
/// The confirmations show as Signal Room floating bottom sheets via ``NSHConfirmation``.
struct HomeTreeDialogs: ViewModifier {
    @Binding var killTarget: HomeKillTarget?
    @Binding var worktreeTarget: ConnectionCard.WorktreeTarget?
    @Binding var worktreeForceTarget: ConnectionCard.WorktreeTarget?
    @Binding var agentTask: HomeAgentTaskTarget?
    /// The page's long-press menus: the row the last one opened on, and the
    /// surface.
    let menus: NSHContextMenus
    let actions: HomeNSHActions

    func body(content: Content) -> some View {
        content
            .onChange(of: killTarget?.id) { _, id in
                guard id != nil, let target = killTarget else { return }
                confirmKill(target)
            }
            .onChange(of: worktreeTarget?.id) { _, id in
                guard id != nil, let target = worktreeTarget else { return }
                confirmRemoval(target)
            }
            .onChange(of: worktreeForceTarget?.id) { _, id in
                guard id != nil, let target = worktreeForceTarget else { return }
                confirmForce(target)
            }
            .appSheet(item: $agentTask) { target in
                AgentTaskNSHPage(initialRepos: target.initialRepos,
                                 load: target.load, start: target.start)
            }
    }

    private func confirmKill(_ target: HomeKillTarget) {
        let shown = NSHConfirmation.present(
            title: target.confirmTitle,
            message: target.message,
            context: target.context,
            symbol: target.symbol,
            actions: [.init(title: target.label, symbol: "xmark.circle.fill", destructive: true) {
                target.perform()
                if killTarget?.id == target.id { killTarget = nil }
            }],
            from: menus.openedView, over: menus.surfaceView,
            cancel: { if killTarget?.id == target.id { killTarget = nil } })
        if !shown { killTarget = nil }
    }

    // A worktree's removal: two stages on purpose: the second appears ONLY
    // when herdr reports the checkout is dirty, the one case where this
    // destroys work that exists nowhere else.

    private func confirmRemoval(_ target: ConnectionCard.WorktreeTarget) {
        let shown = NSHConfirmation.present(
            title: String(localized: "Remove the worktree for \"\(target.sessionName)\"?"),
            message: String(localized: "Deletes the branch checkout under ~/.herdr/worktrees. \(target.repo) itself is untouched."),
            context: target.repo,
            symbol: "folder.badge.minus",
            actions: [.init(title: String(localized: "Remove"), symbol: "trash.fill", destructive: true) { remove(target, force: false) }],
            from: menus.openedView, over: menus.surfaceView,
            cancel: { if worktreeTarget?.id == target.id { worktreeTarget = nil } })
        if !shown { worktreeTarget = nil }
    }

    private func confirmForce(_ target: ConnectionCard.WorktreeTarget) {
        let shown = NSHConfirmation.present(
            title: String(localized: "\"\(target.sessionName)\" has uncommitted changes"),
            message: String(localized: "Those changes exist nowhere else. Removing the worktree throws them away."),
            context: target.repo,
            symbol: "exclamationmark.triangle.fill",
            actions: [.init(title: String(localized: "Delete anyway"), symbol: "trash.fill", destructive: true) { remove(target, force: true) }],
            cancelTitle: String(localized: "Keep it"),
            from: menus.openedView, over: menus.surfaceView,
            cancel: { if worktreeForceTarget?.id == target.id { worktreeForceTarget = nil } })
        if !shown { worktreeForceTarget = nil }
    }

    private func remove(_ item: ConnectionCard.WorktreeTarget, force: Bool) {
        worktreeTarget = nil
        worktreeForceTarget = nil
        Task {
            switch await item.remove(force) {
            case .removed:
                break
            case .needsForce:
                worktreeForceTarget = item
            case .failed(let message):
                actions.present(ConnectionCard.Modal(kind: .notice(ConnectionCard.NoticeRequest(
                    title: String(localized: "Couldn't remove the worktree"),
                    message: message))))
            }
        }
    }
}
