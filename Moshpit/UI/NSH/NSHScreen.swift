import MoshpitKit
import ObjectiveC
import SwiftUI
import UIKit

/// The screens moved from SwiftUI to NSH (`ui/` in the Rust workspace). Each
/// shows whenever the build can host NSH (``isOn``); the switch each had
/// went with F0.
enum NSHScreen: String, CaseIterable, Sendable {
    /// Settings › Recent Log (`RecentLogNSHPage`).
    case recentLog = "recent-log"
    /// Settings › App Icon (`AppIconNSHPage`).
    case appIcon = "app-icon"
    /// Settings › Accent (`AccentNSHPage`).
    case accent
    /// Settings › Voice Input › Recognition (`VoiceEngineNSHPage`).
    case voiceEngine = "voice-engine"
    /// Settings › Voice Input › Language (`VoiceLanguageNSHPage`).
    case voiceLanguage = "voice-language"
    /// Settings itself, the root of its stack (`SettingsNSHPage`).
    case settings
    /// Settings › Send Feedback (`FeedbackNSHPage`).
    case feedback
    /// Settings › Voice Input › Model (`WhisperModelNSHPage`).
    case whisperModel = "whisper-model"
    /// Settings › Theme (`ThemeGalleryNSHPage`).
    case theme
    /// A custom theme's editor (`ThemeEditorNSHPage`), from either Theme
    /// page.
    case themeEditor = "theme-editor"
    /// A custom accent's editor (`AccentEditorNSHPage`), from either Accent
    /// page.
    case accentEditor = "accent-editor"
    /// Home, the app's first screen (`HomeNSHPage`).
    case home
    /// Home's Add Connection and Edit Connection form
    /// (`ConnectionFormNSHPage`).
    case connectionForm = "connection-form"
    /// Settings › SSH Keys (`SSHKeysNSHPage`).
    case sshKeys = "ssh-keys"
    /// SSH Keys › Add Key, also from Select Key (`AddKeyNSHPage`).
    case addKey = "add-key"
    /// Add Connection › Select Key (`KeyPickerNSHPage`).
    case keyPicker = "key-picker"
    /// Settings › Shortcuts (`ShortcutsNSHPage`).
    case shortcuts
    /// Shortcuts › Add Shortcut or a custom shortcut's editor
    /// (`AddShortcutNSHPage`).
    case addShortcut = "add-shortcut"
    /// Settings › Set up this host (`HostSetupNSHPage`).
    case hostSetup = "host-setup"
    /// A connection's terminal (`TerminalNSHPage`): the chrome around the
    /// session's terminal view.
    case terminal
    /// The terminal's windows, sessions or panes (`MuxPickerNSHPage`), from
    /// the breadcrumb and ⌘K. Drawn by NSH whenever the terminal is.
    case muxPicker = "mux-picker"
    /// The terminal's Install Assist (`InstallAssistNSHPage`). Drawn by NSH
    /// whenever the terminal is.
    case installAssist = "install-assist"
    /// A folder of the host, from a path link or the Files key
    /// (`RemoteFolderNSHSheet`). Drawn by NSH whenever the terminal is.
    case remoteFolder = "remote-folder"
    /// A Markdown file of the host, laid out (`MarkdownPreviewNSHPage`),
    /// from a path link or the folder sheet.
    case markdownPreview = "markdown-preview"
    /// Home › a host's sessions (`ui/src/sessions`): pushed from the NSH
    /// Home, which has no SwiftUI page of its own to fall back to.
    case sessions
    /// A server's host key, asked about before a connection trusts it
    /// (`HostKeyNSHPage`), over Home or the terminal.
    case hostKey = "host-key"
    /// A herdr host's New Agent Task (`AgentTaskNSHPage`), from Home's and
    /// the sessions page's rows.
    case agentTask = "agent-task"
    /// Settings › Theme › Import… (`ThemeImportNSHPage`).
    case themeImport = "theme-import"

    /// The name the Rust side runs it by (`Screen::named`).
    var name: String { rawValue }
}

/// What every screen is told before it runs: the language the app shows and
/// the colors of the theme the user picked (`ui/src/screen.rs`'s `Params`).
enum NSHScreenParams {
    /// The language the app shows: the localization the app itself picked,
    /// which the system's list of languages may not lead with.
    static var locale: String { Bundle.main.preferredLocalizations.first ?? "en" }

    /// The params now; `barHeight` is the navigation bar's the screen's page
    /// stands in for, as ``NSHSurface/navigationBarHeight`` measured it, and
    /// `backTitle` the page under it (``NSHSurface/backTitle``).
    @MainActor
    static func current(barHeight: CGFloat? = nil, backTitle: String? = nil) -> [String: Any] {
        let theme = AppThemeCatalog.current
        var params: [String: Any] = [
            "locale": locale,
            "theme": [
                "accent": hex(theme.accent),
                "accentPressed": hex(theme.accentPressed),
                "screenBG": hex(theme.screenBG),
                "terminalBG": hex(theme.terminalBG),
            ],
            // Settings › Appearance (R18): iOS drives light/dark from the window
            // via WindowAppearance (`UIWindow.overrideUserInterfaceStyle`), so
            // surfaces follow the window trait instead of letting NSH stamp
            // explicit styles onto `rootViewController` / `presentedViewController`.
            "appearance": "system",
        ]
        if let barHeight {
            params["bar"] = ["height": barHeight]
        }
        if let backTitle {
            params["back"] = backTitle
        }
        return params
    }

    /// What a screen's colors come from: the theme picked and its accent
    /// (a custom accent edited keeps its id). Read in a view's body, it
    /// follows them (Observation): ``NSHPage`` runs its screen again when
    /// it changes.
    @MainActor
    static var themeKey: String {
        let theme = AppThemeCatalog.current
        return theme.id + hex(theme.accent)
    }

    /// `color` as `#RRGGBB` (sRGB, opaque: a theme's colors are).
    static func hex(_ color: Color) -> String {
        var red: CGFloat = 0, green: CGFloat = 0, blue: CGFloat = 0, alpha: CGFloat = 0
        UIColor(color).getRed(&red, green: &green, blue: &blue, alpha: &alpha)
        let byte = { (c: CGFloat) in Int((min(max(c, 0), 1) * 255).rounded()) }
        return String(format: "#%02X%02X%02X", byte(red), byte(green), byte(blue))
    }
}

/// An NSH screen as a page pushed in a SwiftUI `NavigationStack`, under
/// spike G5's three rules (docs/nsh/DESIGN.md §3.6):
///
/// 1. It ignores every safe area, the keyboard's included (`nshPage()`): the
///    screen lays out the status bar, the home indicator and the keyboard
///    itself. SwiftUI avoiding the keyboard too would lift the screen's
///    bottom a second keyboard height.
/// 2. SwiftUI's navigation bar is hidden (`nshPage()`): the screen draws its
///    own (`ui/src/nav_bar.rs`) and tells the host when its back button is
///    pressed (`{"ev": "back"}`), which pops the stack.
/// 3. A rebuild hands over: what the screen shows lives in the host's model,
///    not in the surface, so a surface SwiftUI makes again (a new identity,
///    the page pushed again) starts from the model's state (`attach`), and a
///    screen that holds the keyboard (the terminal's) tells the host before
///    NSH rebuilds its view. The Recent Log page holds no first responder.
///
/// The screen runs once the surface is in a window: then the navigation bar
/// it stands in for can be measured (56 pt tall in a sheet, 50 or 44 pt
/// elsewhere), and its own bar takes that size. When no surface can be made
/// or the screen will not run (`onFailure`), the page shows its SwiftUI one
/// instead.
///
/// A screen is told the accent's colors when it runs, and a running one
/// can't be told new ones; so when the accent changes (``NSHScreenParams/themeKey``)
/// the page runs its screen again on a new surface, which starts from the
/// host's model as rule 3 has it. Nothing above the page is made again
/// (B293).
struct NSHPage: View {
    let screen: NSHScreen
    /// Which page of a screen of several (`ui/src/screen.rs`'s
    /// `Params.page`: Settings' pages); nil: its first.
    var page: String? = nil
    /// What this screen alone is told when it runs, beside the app's
    /// params (the terminal: its terminal theme's background). A running
    /// screen can't be told new ones either: when they change, so must
    /// `paramsKey`, and the page runs its screen again, as for the accent.
    var params: [String: Any] = [:]
    var paramsKey: String = ""
    var prepare: (NSHSurface) -> Void = { _ in }
    var attach: (NSHSurface) -> Void = { _ in }
    var onMessage: ([String: Any]) -> Void = { _ in }
    /// What the screen tells, read by its own event type (``PageEvent``,
    /// E6b): set, it hears every event its screen's type knows, and
    /// `onMessage` the rest.
    var onEvent: ((PageEvent) -> Void)? = nil
    var onFailure: () -> Void = {}

    var body: some View {
        NSHPageSurface(screen: screen, page: page, params: params, prepare: prepare, attach: attach,
                       onMessage: onMessage, onEvent: onEvent, onFailure: onFailure)
            .id(NSHScreenParams.themeKey + paramsKey)
    }
}

/// ``NSHPage``'s surface, for one theme.
private struct NSHPageSurface: UIViewRepresentable {
    let screen: NSHScreen
    var page: String?
    /// ``NSHPage/params``.
    var params: [String: Any] = [:]
    /// The surface was made, the screen does not run yet: register the
    /// page's own native components.
    /// The surface was made and the screen is about to run on it: register
    /// the page's own native components (those bound to its model, such as
    /// a field whose text must stay in the host).
    var prepare: (NSHSurface) -> Void = { _ in }
    /// The surface was made and runs the screen: post it the current state.
    /// The latest one the page gave is called (``Coordinator``), so it can
    /// hand the model the state the body has now.
    var attach: (NSHSurface) -> Void = { _ in }
    /// What the screen tells the host, on the main thread.
    var onMessage: ([String: Any]) -> Void = { _ in }
    /// ``NSHPage/onEvent``.
    var onEvent: ((PageEvent) -> Void)? = nil
    /// No surface could be made, or the screen would not run.
    var onFailure: () -> Void = {}

    /// The page's latest `attach`, its state as the page's body last had
    /// it: a screen run (or run again) starts from the page's current state
    /// whatever `onAppear` did or didn't do before it (B366).
    final class Coordinator {
        var attach: (NSHSurface) -> Void

        init(attach: @escaping (NSHSurface) -> Void) {
            self.attach = attach
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(attach: attach)
    }

    func makeUIView(context: Context) -> UIView {
        let initialBackground = Self.initialBackgroundColor(screen: screen, params: params)
        guard let surface = NSHSurface.make() else {
            DispatchQueue.main.async(execute: onFailure)
            let fallback = UIView()
            fallback.backgroundColor = initialBackground
            return fallback
        }
        surface.backgroundColor = initialBackground
        surface.onMessage = onMessage
        surface.onEvent = onEvent
        prepare(surface)
        let (screen, page, extra, onFailure) = (screen, page, params, onFailure)
        let coordinator = context.coordinator
        let start: (NSHSurface) -> Void = { surface in
            let barHeight = surface.navigationBarHeight
            var params = NSHScreenParams.current(barHeight: barHeight, backTitle: surface.backTitle)
                .merging(extra) { _, own in own }
            if let page { params["page"] = page }
            guard surface.run(screen: screen.name, params: params) else {
                NSHDiagnostics.error("NSH screen \(screen.name) did not run")
                // Not inside UIKit's window callback, where SwiftUI state
                // must not change.
                return DispatchQueue.main.async(execute: onFailure)
            }
            Log.ui.info("NSH screen \(screen.name, privacy: .public) runs, bar \(barHeight.map { "\($0) pt" } ?? "standard", privacy: .public)")
            coordinator.attach(surface)
            NSHWatch.watch(surface)
        }
        surface.onWindow = start
        // Retry under a body that failed: the screen again, on this surface,
        // from the page's state (B366).
        surface.onRetry = { [weak surface] in
            guard let surface else { return }
            start(surface)
        }
        return surface
    }

    /// The surface's ground before the NSH engine mounts its first batch, so a
    /// push or sheet never flashes transparent or black on its first frames.
    /// `muxPicker` stays clear so iOS 26's Liquid Glass sheet surface shows through.
    @MainActor
    private static func initialBackgroundColor(screen: NSHScreen, params: [String: Any]) -> UIColor {
        switch screen {
        case .muxPicker:
            return .clear
        case .terminal:
            return NSHHostComponents.color(params["terminal"]) ?? UIColor(Ink.terminalBG)
        default:
            return UIColor(Ink.pageBG)
        }
    }

    func updateUIView(_ uiView: UIView, context: Context) {
        (uiView as? NSHSurface)?.onMessage = onMessage
        (uiView as? NSHSurface)?.onEvent = onEvent
        context.coordinator.attach = attach
    }
}

/// Restores UIKit's native edge-swipe interactive pop gesture for NSH pages
/// pushed onto a SwiftUI `NavigationStack` whose navigation bar is hidden
/// (`.toolbar(.hidden, for: .navigationBar)` / `.navigationBarHidden(true)`).
///
/// UIKit disables `interactivePopGestureRecognizer` whenever the bar is hidden
/// unless its delegate explicitly permits the gesture to begin when the stack
/// has more than one controller.
@MainActor
enum NSHInteractivePop {
    /// Optional hook allowing a pushed screen (e.g. the terminal) to veto or
    /// coordinate edge-swipe pop when another gesture owns the leading edge.
    static var shouldBegin: (@MainActor (UINavigationController, UIGestureRecognizer) -> Bool)?

    private nonisolated(unsafe) static var delegateKey: UInt8 = 0

    /// Ensures the enclosing `UINavigationController` of `view` keeps its
    /// interactive pop gesture enabled and installs a lightweight delegate once.
    static func configure(for view: UIView) {
        guard let navigation = navigationController(for: view),
              let gesture = navigation.interactivePopGestureRecognizer
        else { return }
        gesture.isEnabled = true
        if let existing = objc_getAssociatedObject(navigation, &delegateKey) as? Delegate {
            if gesture.delegate !== existing {
                gesture.delegate = existing
            }
            return
        }
        let delegate = Delegate(navigationController: navigation)
        objc_setAssociatedObject(navigation, &delegateKey, delegate, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        gesture.delegate = delegate
    }

    private static func navigationController(for view: UIView) -> UINavigationController? {
        var responder: UIResponder? = view
        while let next = responder?.next {
            if let nav = next as? UINavigationController { return nav }
            if let vc = next as? UIViewController, let nav = vc.navigationController { return nav }
            responder = next
        }
        return nil
    }

    @MainActor
    private final class Delegate: NSObject, UIGestureRecognizerDelegate {
        private weak var navigationController: UINavigationController?

        init(navigationController: UINavigationController) {
            self.navigationController = navigationController
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let nav = navigationController,
                  nav.viewControllers.count > 1,
                  nav.transitionCoordinator == nil,
                  !nav.isBeingDismissed
            else { return false }
            if let hook = NSHInteractivePop.shouldBegin {
                return hook(nav, gestureRecognizer)
            }
            return true
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldBeRequiredToFailBy otherGestureRecognizer: UIGestureRecognizer) -> Bool {
            guard gestureRecognizer === navigationController?.interactivePopGestureRecognizer else { return false }
            // The system edge-pan fails immediately outside the leading edge strip,
            // so requiring pan gestures to wait on it protects edge-back without
            // delaying drags anywhere else on the page.
            return otherGestureRecognizer is UIPanGestureRecognizer
        }
    }
}

extension View {
    /// Rules 1 and 2 of ``NSHPage``: no safe area (the keyboard's neither;
    /// the sides' kept beside the iPad's sidebar, ``NSHPageSafeArea``), no
    /// SwiftUI navigation bar.
    func nshPage() -> some View {
        modifier(NSHPageSafeArea())
            .toolbar(.hidden, for: .navigationBar)
    }
}
