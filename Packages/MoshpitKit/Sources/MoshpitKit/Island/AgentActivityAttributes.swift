import Foundation
#if canImport(ActivityKit)
import ActivityKit

/// Live Activity payload for the Vibe Island. ONE aggregate activity for all of
/// Moshpit: its ``ContentState`` carries the list of currently-active agent panes
/// (most-urgent first). The Dynamic Island pill shows the single headline agent
/// (iOS only renders one activity in the pill); the lock screen / expanded view
/// shows the list. Shared between the app target and the MoshpitIsland extension.
///
/// A "row only when a pane is actually doing something" is what keeps the lock
/// screen clean — idle shells never appear (the old design minted a card per
/// *connection* and stacked identical "work" cards).
public struct AgentActivityAttributes: ActivityAttributes {
    public enum AgentState: String, Codable, Hashable {
        case working      // output flowing — agent is busy
        case attention    // BEL / prompt — agent waits for the human
        case done         // was working, now quiet — finished its turn
        case idle         // quiet, nothing notable

        /// Resolved against `Bundle.main` — the app's, the widget's or the
        /// share extension's own catalog; scripts/gen/gen_xcstrings.py puts
        /// these four keys in all three.
        public var label: String {
            switch self {
            case .working:   return AppLanguage.string("working")
            case .attention: return AppLanguage.string("needs you")
            case .done:      return AppLanguage.string("done")
            case .idle:      return AppLanguage.string("idle")
            }
        }

        /// Urgency for sorting + which one the pill shows. Lower = more urgent.
        public var rank: Int {
            switch self {
            case .attention: return 0
            case .working:   return 1
            case .done:      return 2
            case .idle:      return 3
            }
        }
    }

    /// One watched agent pane.
    public struct Agent: Codable, Hashable, Identifiable {
        /// "<connectionUUID>:<paneId>" — stable across updates.
        public var id: String
        public var connectionId: String
        /// tmux pane id ("%N") — the target for the Live Activity Allow/Deny
        /// buttons (see ``AgentApprovalIntent``).
        public var paneId: String
        /// Foreground command being watched, e.g. "claude", "cargo", "node".
        public var command: String
        /// Where it lives: "work · 2:rednote" (host · window:pane). The
        /// cards' wording; the island and the lock screen say ``place``.
        public var location: String
        /// Where it is as Home says it: "moshpit · mac", Home's name for the
        /// pane (its workspace, a window someone named, its folder) and the
        /// host, or the host alone — never a window's raw title (a version,
        /// "3: 1"). Decided in Rust (`moshpit-agents`); nil from older builds.
        public var place: String?
        /// What the agent is actually doing / asking — the hook's `@moshpit_title`
        /// (e.g. "Bash: npm install", or the permission message). nil on the
        /// output heuristic (no precise content) and for older-build activities.
        public var detail: String?
        public var state: AgentState
        /// When the pane entered its current state — drives the live timer.
        public var startedAt: Date
        /// When its connection dropped (B662): shown as it was, greyed, its
        /// time stopped there. nil while connected, and from older builds.
        public var pausedAt: Date?

        public var isPaused: Bool { pausedAt != nil }

        public init(id: String, connectionId: String, paneId: String, command: String,
                    location: String, place: String? = nil, detail: String? = nil,
                    state: AgentState, startedAt: Date, pausedAt: Date? = nil) {
            self.id = id; self.connectionId = connectionId; self.paneId = paneId
            self.command = command; self.location = location; self.place = place
            self.detail = detail; self.state = state; self.startedAt = startedAt
            self.pausedAt = pausedAt
        }

        /// The agent's name: its command ("claude"), "shell" for none.
        public var name: String { command.isEmpty ? "shell" : command }

        /// The line saying where it is: ``place``, else (an older build's
        /// activity) ``location``.
        public var whereabouts: String {
            if let place, !place.isEmpty { return place }
            return location
        }
    }

    public struct ContentState: Codable, Hashable {
        /// Active agents, urgency-first, capped (see ``AgentActivityMonitor``).
        public var agents: [Agent]
        public var workingCount: Int
        public var attentionCount: Int
        /// Deep link for a whole-activity tap → the headline agent's pane.
        public var headlineDeepLink: String?
        /// Which agent the Dynamic Island pill shows, when the user has cycled
        /// past the most-urgent one (the "switch agent" control). nil = default
        /// (most urgent). Decodes to nil for activities from older builds.
        public var headlineId: String?
        /// The companion's still for the headline's state (a ``PixelSprite``,
        /// `px1:`), and its sleeping one for when the activity goes stale; nil
        /// while the companion is off (today's dot shows) and for activities
        /// from older builds.
        public var companion: String?
        public var companionStale: String?

        /// The agent the Dynamic Island pill represents — the cycled-to one if
        /// set and still present, otherwise the most-urgent (first).
        public var headline: Agent? {
            if let headlineId, let pick = agents.first(where: { $0.id == headlineId }) { return pick }
            return agents.first
        }

        public init(agents: [Agent], workingCount: Int, attentionCount: Int,
                    headlineDeepLink: String? = nil, headlineId: String? = nil,
                    companion: String? = nil, companionStale: String? = nil) {
            self.agents = agents; self.workingCount = workingCount; self.attentionCount = attentionCount
            self.headlineDeepLink = headlineDeepLink; self.headlineId = headlineId
            self.companion = companion; self.companionStale = companionStale
        }

        /// What the compact pill's trailing side says (B597): the headline's
        /// state, which is the most urgent agent's. Anyone needing you wins:
        /// an amber "!" for one, the waiting hand and their count for
        /// several (never a bare number); else working shows what the headline
        /// agent is doing (SF Symbol for build/edit/search/terminal/thinking)
        /// plus the working count when > 1; done a check, idle its dot; its
        /// connection dropped (B662), held.
        public enum WorkingAction: String, Equatable, Sendable, CaseIterable {
            case build
            case edit
            case search
            case terminal
            case thinking

            public var symbolName: String {
                switch self {
                case .build:    return "hammer"
                case .edit:     return "pencil"
                case .search:   return "magnifyingglass"
                case .terminal: return "terminal"
                case .thinking: return "sparkles"
                }
            }

            /// Infers the compact action symbol from the headline's detail
            /// (`@moshpit_title`, e.g. `"Bash: cargo test"`, `"Edit: foo.swift"`)
            /// and foreground command (`"claude"`, `"cargo"`, etc.).
            public static func classify(detail: String?, command: String) -> WorkingAction {
                if let detail = detail?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !detail.isEmpty {
                    if let action = classifyDetail(detail) {
                        return action
                    }
                }
                return classifyCommand(command)
            }

            private static func classifyDetail(_ detail: String) -> WorkingAction? {
                if let colon = detail.firstIndex(of: ":") {
                    let prefix = String(detail[..<colon])
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                        .lowercased()
                    let remainder = String(detail[detail.index(after: colon)...])
                    if editToolNames.contains(prefix) { return .edit }
                    if searchToolNames.contains(prefix) { return .search }
                    if shellToolNames.contains(prefix) {
                        let tokens = tokenize(remainder)
                        return isBuildCommand(tokens) ? .build : .terminal
                    }
                }
                let tokens = tokenize(detail)
                if isBuildCommand(tokens) { return .build }
                if !tokens.isDisjoint(with: editKeywords) { return .edit }
                if !tokens.isDisjoint(with: searchKeywords) { return .search }
                if !tokens.isDisjoint(with: shellKeywords) { return .terminal }
                return nil
            }

            private static func classifyCommand(_ command: String) -> WorkingAction {
                let name = (command as NSString).lastPathComponent.lowercased()
                let tokens = tokenize(name)
                if !tokens.isDisjoint(with: buildBinaries) { return .build }
                if !tokens.isDisjoint(with: shellBinaries) { return .terminal }
                return .thinking
            }

            private static func tokenize(_ text: String) -> Set<String> {
                let parts = text.lowercased().split { ch in
                    !(ch.isASCII && (ch.isLetter || ch.isNumber))
                }
                return Set(parts.map(String.init))
            }

            private static func isBuildCommand(_ tokens: Set<String>) -> Bool {
                if !tokens.isDisjoint(with: unambiguousBuildTokens) { return true }
                let hasRunner = !tokens.isDisjoint(with: buildRunners)
                let hasVerb = !tokens.isDisjoint(with: buildVerbs)
                return hasRunner && hasVerb
            }

            private static let editToolNames: Set<String> = [
                "edit", "multiedit", "write", "notebookedit", "patch", "apply_patch", "replace"
            ]
            private static let searchToolNames: Set<String> = [
                "read", "grep", "glob", "find", "search", "webfetch", "websearch",
                "fetch", "ls", "list", "view", "browse", "explore"
            ]
            private static let shellToolNames: Set<String> = [
                "bash", "shell", "run", "exec", "cmd", "command", "terminal"
            ]
            private static let editKeywords: Set<String> = [
                "edit", "write", "multiedit", "patch", "refactor", "writing", "editing"
            ]
            private static let searchKeywords: Set<String> = [
                "read", "grep", "glob", "search", "searching", "reading", "webfetch", "websearch"
            ]
            private static let shellKeywords: Set<String> = [
                "bash", "shell", "git", "curl", "ssh", "docker"
            ]
            private static let unambiguousBuildTokens: Set<String> = [
                "xcodebuild", "pytest", "jest", "vitest", "clippy", "tsc",
                "eslint", "rustfmt", "swiftlint", "typecheck"
            ]
            private static let buildRunners: Set<String> = [
                "cargo", "npm", "pnpm", "yarn", "bun", "swift", "go", "make", "gradle"
            ]
            private static let buildVerbs: Set<String> = [
                "test", "build", "check", "lint", "compile"
            ]
            private static let buildBinaries: Set<String> = [
                "cargo", "xcodebuild", "pytest", "jest", "vitest", "tsc",
                "swiftc", "make", "gradle", "rustc"
            ]
            private static let shellBinaries: Set<String> = [
                "bash", "zsh", "sh", "fish", "git", "ssh", "scp", "docker",
                "npm", "pnpm", "yarn", "python", "python3", "node"
            ]
        }

        public enum CompactSignal: Equatable {
            case waiting(count: Int)
            case working(action: WorkingAction, count: Int)
            case done
            case quiet
            case paused
        }

        public var compactSignal: CompactSignal? {
            if attentionCount > 0 { return .waiting(count: attentionCount) }
            guard let headline else { return nil }
            // Its connection dropped (B662): held, not counted live.
            if headline.isPaused { return .paused }
            switch headline.state {
            case .attention: return .waiting(count: 1)
            case .working:
                let action = WorkingAction.classify(detail: headline.detail, command: headline.command)
                return .working(action: action, count: max(1, workingCount))
            case .done: return .done
            case .idle: return .quiet
            }
        }

        /// The companion's still to show: the sleeping one once stale.
        public func companionStill(stale: Bool) -> String? {
            stale ? (companionStale ?? companion) : companion
        }
    }

    /// Bumped if the schema changes so stale activities can be ended. 2: the
    /// companion's stills.
    public var schemaVersion: Int = 2

    public init(schemaVersion: Int = 2) {
        self.schemaVersion = schemaVersion
    }
}
#endif
