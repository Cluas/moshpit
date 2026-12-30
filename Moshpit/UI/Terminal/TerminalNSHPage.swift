import MoshpitKit
import SwiftUI
import UIKit

/// The terminal screen drawn by NSH (`ui/src/terminal`, ``NSHScreen/terminal``).
///
/// ``TerminalScreen`` stays the owner of everything that is not drawn: the
/// session and its lifecycle (connect, reconnect, the protocol switch,
/// leaving), the person's keyboard intent, the sheets, popovers, cards and
/// pickers it presents, the hardware keyboard's commands. It reads what the
/// chrome shows from its session (``TerminalNSHChrome``) and hands it to
/// this page; the page posts it to
/// the screen when it changes, and turns what the screen tells it into
/// ``TerminalNSHIntent``s for the screen to perform. The terminal itself is
/// the session's, shown by the page's ``TerminalNSHStage`` in the slot the
/// screen lays out.
///
/// G5's three rules (``NSHPage``): the page ignores every safe area, the
/// keyboard's included — the screen rides the keyboard itself, the
/// shortcut bar on the keyboard's own curve; SwiftUI's bar is hidden; a
/// rebuild hands over (the model and the stage live with the screen, a
/// surface made again starts from them).
struct TerminalNSHPage<Anchors: View>: View {
    let model: TerminalNSHModel
    let chrome: TerminalNSHChrome
    let bar: TerminalNSHBar
    /// The session's panes a sideways swipe walks.
    let switcher: TerminalNSHSwitcher
    let diagnostics: TerminalNSHDiagnostics
    /// The panels' controllers, while each is up.
    let dictation: VoiceDictationController?
    let attachment: ImageAttachmentController?
    let preview: RemotePreviewModel?
    /// What asks for the screens of panes the phone doesn't show (B751):
    /// the session's tmux control (SSH's or mosh's), or its herdr's.
    var snapshots: (any PaneSnapshotting)? = nil
    /// What the slot shows, and how the keyboard and a sheet's hold treat it.
    let target: TerminalNSHStage.Target?
    let focus: TerminalFocusPolicy
    let geometryHeld: Bool
    let appearance: TerminalNSHStage.Appearance
    let onPaste: (String) -> Void
    /// A swipe (or VoiceOver's step) asks for this pane: the page's order.
    let onSelectPane: (String) -> Void
    let perform: (TerminalNSHIntent) -> Void
    var onFailure: () -> Void = {}
    /// The host's popovers and their anchors, laid over the page where the
    /// screen says the pieces they hang from are (``TerminalNSHModel/anchors``).
    @ViewBuilder var anchors: () -> Anchors

    var body: some View {
        ZStack(alignment: .topLeading) {
            NSHPage(
                screen: .terminal,
                params: ["terminal": terminalBackground],
                paramsKey: terminalBackground,
                prepare: { surface in model.prepare(surface) },
                attach: { surface in model.attach(surface, chrome: chrome, bar: bar, diagnostics: diagnostics) },
                onMessage: { message in
                    guard let intent = model.handle(message) else { return }
                    perform(intent)
                },
                onFailure: onFailure)
            anchors()
        }
        // Every safe area, but the sides' beside the iPad's sidebar (B843).
        .modifier(NSHPageSafeArea())
        .toolbar(.hidden, for: .navigationBar)
        .onAppear { update() }
        // The changed values themselves, never the view's captured ones: an
        // action can run with the previous body's `self`, and posted the
        // chrome one change late (the veil stayed up after the reconnect).
        .onChange(of: chrome) { _, new in model.update(new) }
        .onChange(of: bar) { _, new in model.update(new) }
        .onChange(of: switcher) { _, new in model.update(new) }
        .onChange(of: diagnostics) { _, new in model.update(new) }
        .onChange(of: dictation.map(ObjectIdentifier.init)) { model.watch(dictation: dictation) }
        .onChange(of: attachment.map(ObjectIdentifier.init)) { model.watch(attachment: attachment) }
        .onChange(of: preview.map(ObjectIdentifier.init)) { model.watch(preview: preview) }
        .onChange(of: snapshots.map { ObjectIdentifier($0) }) { model.watch(snapshots: snapshots) }
        // A protocol switch's swap is at once (`chrome.still`): the two
        // change in one value, so the swap reads the switch it belongs to.
        .onChange(of: StageShown(target: target, instant: chrome.still)) { _, new in
            model.stage.show(new.target, instant: new.instant)
        }
        .onChange(of: focus) { _, new in model.stage.apply(focus: new, geometryHeld: geometryHeld) }
        .onChange(of: geometryHeld) { _, new in model.stage.apply(focus: focus, geometryHeld: new) }
        .onChange(of: appearance) { _, new in model.stage.apply(appearance: new) }
    }

    /// The terminal theme's background (`#RRGGBB`): the screen's chrome is
    /// light on a light one (`ui/src/screen.rs`, `Params.terminal`), and
    /// runs again when it changes.
    private var terminalBackground: String {
        NSHScreenParams.hex(appearance.theme.background)
    }

    private func update() {
        model.stage.onPaste = onPaste
        model.stage.onSwitchPane = { pane, _ in onSelectPane(pane) }
        model.stage.apply(appearance: appearance)
        model.stage.apply(focus: focus, geometryHeld: geometryHeld)
        model.stage.show(target, instant: chrome.still)
        model.update(chrome)
        model.update(bar)
        model.update(switcher)
        model.update(diagnostics)
        model.watch(dictation: dictation)
        model.watch(attachment: attachment)
        model.watch(preview: preview)
        model.watch(snapshots: snapshots)
    }
}

// MARK: - The model

/// What the NSH terminal page keeps across a surface made again: the
/// stage with the terminal, what the screen was last told, where the bar's
/// pieces are.
@MainActor @Observable
final class TerminalNSHModel {
    let stage = TerminalNSHStage()
    /// The shown terminal's ground, when it isn't the theme's background
    /// (B496): the chrome sends it to the page.
    private(set) var ground: UInt32?
    /// Whether the active terminal is scrolled up into scrollback history.
    private(set) var scrolledUp = false
    /// Provides engine/language menu entries for the voice panel badge.
    @ObservationIgnored var dictationEngines: () -> [[String: Any]] = { [] }

    /// The swipe's one-time hint was shown on this device
    /// (``TerminalNSHSwitcher/hintSeenKey``).
    private(set) var hintSeen = UserDefaults.standard.bool(forKey: TerminalNSHSwitcher.hintSeenKey)

    init() {
        stage.onGround = { [weak self] ground in self?.ground = ground }
        stage.onScrollbackChanged = { [weak self] scrolled in self?.scrolledUp = scrolled }
        stage.onSwiping = { [weak self] active in self?.surface?.post(["op": "swipe", "active": active]) }
        stage.onShowAll = { [weak self] in self?.surface?.post(["op": "overview", "open": true]) }
        stage.peekRows = { [weak self] pane in self?.swipeRows[pane] }
    }
    @ObservationIgnored private weak var surface: NSHSurface?
    @ObservationIgnored private(set) var chrome: TerminalNSHChrome?
    @ObservationIgnored private(set) var bar: TerminalNSHBar?
    @ObservationIgnored private(set) var switcher: TerminalNSHSwitcher?
    @ObservationIgnored private(set) var diagnostics: TerminalNSHDiagnostics?
    /// Hangs the page's action sheets from the piece they belong to.
    @ObservationIgnored private let dialogAnchor = NSHDialogAnchor()
    /// Starts what the surface moves with the keyboard (the shortcut bar)
    /// when the keyboard starts, not when its notification came. Off for
    /// one launch with `-MOSHPIT_NSH_KEYBOARD_ALIGN 0` (to measure NSH's own).
    @ObservationIgnored private(set) var keyboardAlign: NSHKeyboardAlign?
    /// Reconciles real keyboard overlap against the surface after rotation or hide
    /// so stale NSH keyboard heights cannot hide the shortcut bar.
    @ObservationIgnored private var keyboardInsetMonitor: TerminalKeyboardInsetMonitor?
    private(set) var keyboardInset: Double? = nil
    /// The panels' controllers, and what each panel was last told.
    @ObservationIgnored private weak var dictation: VoiceDictationController?
    @ObservationIgnored private weak var attachment: ImageAttachmentController?
    @ObservationIgnored private weak var preview: RemotePreviewModel?
    @ObservationIgnored private var panels: [String: TerminalNSHPanel] = [:]
    @ObservationIgnored private var level: Float?
    /// The pane overview's long-press menus (`overview-pane-<id>`): on the
    /// surface only while the overview is up, so the terminal's own long
    /// press never waits on them.
    @ObservationIgnored private let overviewMenus = NSHContextMenus()
    @ObservationIgnored private var overviewOpen = false

    /// Where the screen's breadcrumb and transport pill are, in the page's
    /// points: the host's popovers hang from them.
    struct Anchors: Equatable {
        var breadcrumb: CGRect?
        var pill: CGRect?
    }
    private(set) var anchors = Anchors()

    /// The surface is made, the screen about to run on it: the host's
    /// components first.
    func prepare(_ surface: NSHSurface) {
        TerminalNSHComponents.register(on: surface, stage: stage)
        TerminalNSHBottomComponents.register(on: surface) { [weak self] id in
            self?.attachment?.attachments.first { "\($0.id)" == id }?.thumbnail
        }
    }

    /// `surface` shows the terminal from now on: everything as it is.
    func attach(_ surface: NSHSurface) {
        self.surface = surface
        let key = "MOSHPIT_NSH_KEYBOARD_ALIGN"
        let off = UserDefaults.standard.object(forKey: key) != nil && !UserDefaults.standard.bool(forKey: key)
        if !off { keyboardAlign = NSHKeyboardAlign(surface: surface) }
        keyboardInset = nil
        keyboardInsetMonitor?.invalidate()
        keyboardInsetMonitor = TerminalKeyboardInsetMonitor(surface: surface) { [weak self] next in
            guard let self else { return }
            let changed = switch (self.keyboardInset, next) {
            case (nil, nil): false
            case (.some(let a), .some(let b)): abs(a - b) > 0.5
            default: true
            }
            if changed {
                self.keyboardInset = next
                if var bar = self.bar, bar.keyboardInset != next {
                    bar.keyboardInset = next
                    self.bar = bar
                    self.surface?.post(bar.message)
                }
            }
        }
        if let chrome { surface.post(chrome.message) }
        if let bar { surface.post(bar.message) }
        if let switcher { surface.post(switcher.message) }
        if let diagnostics { surface.post(diagnostics.message) }
        for (op, panel) in panels.sorted(by: { $0.key < $1.key }) {
            surface.post(TerminalNSHPanel.message(op, panel))
        }
        if let level { surface.post(TerminalNSHPanel.level(level)) }
    }

    /// ``attach(_:)``, the model filled from the chrome, bar and diagnostics
    /// the page's body has now where it has none (B366): the screen starts
    /// from the page's state whether or not `onAppear` came first. What the
    /// model has is newer (`onChange` keeps it: the veil) and stays.
    func attach(_ surface: NSHSurface, chrome: TerminalNSHChrome, bar: TerminalNSHBar,
                diagnostics: TerminalNSHDiagnostics) {
        self.surface = nil
        if self.chrome == nil { update(chrome) }
        if self.bar == nil { update(bar) }
        if self.diagnostics == nil { update(diagnostics) }
        attach(surface)
    }

    func update(_ chrome: TerminalNSHChrome) {
        guard chrome != self.chrome else { return }
        self.chrome = chrome
        surface?.post(chrome.message)
    }

    /// Posts `message` (one of the screen's) to it, if it runs.
    @discardableResult
    func post(_ message: [String: Any]) -> Bool {
        surface?.post(message) ?? false
    }

    func update(_ bar: TerminalNSHBar) {
        guard bar != self.bar else { return }
        self.bar = bar
        surface?.post(bar.message)
    }

    func noteSurfaceSizeChanged() {
        keyboardInsetMonitor?.noteGeometryChanged()
    }

    func update(_ switcher: TerminalNSHSwitcher) {
        guard switcher != self.switcher else { return }
        self.switcher = switcher
        surface?.post(switcher.message)
        if overviewOpen { armOverviewMenus() }
    }

    func update(_ diagnostics: TerminalNSHDiagnostics) {
        guard diagnostics != self.diagnostics else { return }
        self.diagnostics = diagnostics
        surface?.post(diagnostics.message)
    }

    // MARK: The panels

    /// Posts panel `op`'s state when it changed (nil: the panel goes).
    private func show(_ op: String, _ panel: TerminalNSHPanel?) {
        guard panels[op] != panel else { return }
        panels[op] = panel
        surface?.post(TerminalNSHPanel.message(op, panel))
    }

    /// Which controllers' observation chains are current: a chain left by a
    /// controller since replaced stops at its next change.
    @ObservationIgnored private var chains: [String: Int] = [:]

    private func chain(_ op: String) -> Int {
        let next = (chains[op] ?? 0) + 1
        chains[op] = next
        return next
    }

    func watch(dictation controller: VoiceDictationController?) {
        if controller === dictation, (controller == nil) == (panels["dictation"] == nil) { return }
        dictation = controller
        level = nil
        observeDictation(chain("dictation"))
        observeLevel(chain("level"))
    }

    /// The voice panel follows its controller (Observation, re-armed on
    /// every change), its level on its own: the meter moves many times a
    /// second, the panel does not.
    private func observeDictation(_ id: Int) {
        guard chains["dictation"] == id else { return }
        guard let controller = dictation else { return show("dictation", nil) }
        let engines = dictationEngines()
        let panel = withObservationTracking {
            TerminalNSHPanel.dictation(controller, engines: engines)
        } onChange: { [weak self] in
            DispatchQueue.main.async { self?.observeDictation(id) }
        }
        show("dictation", panel)
    }

    /// Re-posts the dictation panel (e.g. after switching engine/language in
    /// settings) without tearing down the observation chain.
    func refreshDictation() {
        guard let id = chains["dictation"] else { return }
        observeDictation(id)
    }

    private func observeLevel(_ id: Int) {
        guard chains["level"] == id, let controller = dictation else { return }
        let level = withObservationTracking {
            controller.level
        } onChange: { [weak self] in
            DispatchQueue.main.async { self?.observeLevel(id) }
        }
        guard level != self.level else { return }
        self.level = level
        surface?.post(TerminalNSHPanel.level(level))
    }

    func watch(attachment controller: ImageAttachmentController?) {
        if controller === attachment, (controller == nil) == (panels["attachment"] == nil) { return }
        attachment = controller
        observeAttachment(chain("attachment"))
    }

    private func observeAttachment(_ id: Int) {
        guard chains["attachment"] == id else { return }
        guard let controller = attachment else { return show("attachment", nil) }
        let panel = withObservationTracking {
            TerminalNSHPanel.attachment(controller)
        } onChange: { [weak self] in
            DispatchQueue.main.async { self?.observeAttachment(id) }
        }
        show("attachment", panel)
    }

    func watch(preview model: RemotePreviewModel?) {
        if model === preview, (model == nil) == (panels["preview"] == nil) { return }
        preview = model
        observePreview(chain("preview"))
    }

    private func observePreview(_ id: Int) {
        guard chains["preview"] == id else { return }
        guard let model = preview else { return show("preview", nil) }
        let panel = withObservationTracking {
            TerminalNSHPanel.preview(model)
        } onChange: { [weak self] in
            DispatchQueue.main.async { self?.observePreview(id) }
        }
        show("preview", panel)
    }

    /// The session's tmux or herdr control, for the snapshots of panes not
    /// shown (B751): each one posted as that pane's picture, to the overview
    /// while it is open, and to the swipe's strip while that pane is still
    /// one either side.
    @ObservationIgnored private weak var snapshots: (any PaneSnapshotting)?
    /// The panes either side the swipe's strip last asked about.
    @ObservationIgnored private var swipePanes: Set<String> = [] {
        didSet { swipeRows = swipeRows.filter { swipePanes.contains($0.key) } }
    }
    /// Their screens, as posted: what the swipe's peek shows.
    @ObservationIgnored private var swipeRows: [String: [String]] = [:]

    func watch(snapshots control: (any PaneSnapshotting)?) {
        guard control !== snapshots else { return }
        snapshots?.onPaneSnapshot = nil
        snapshots = control
        control?.onPaneSnapshot = { [weak self] pane, rows in
            guard let self else { return }
            // The screen's pictures are text; the peek draws the colours.
            let text = PaneSnapshotText.plain(rows)
            if self.overviewOpen {
                _ = self.post(["op": "pictures", "panes": [pane: text]])
            }
            if self.swipePanes.contains(pane) {
                self.swipeRows[pane] = rows
                _ = self.post(["op": "swipe-pictures", "panes": [pane: text]])
            }
        }
    }

    /// The overview's long-press menus while it is up, for the panes of the
    /// tree the switcher has: Open, New Pane, Rename window…, Kill pane…
    /// (herdr: tab, Close). A pick goes back to the page, which asks before
    /// the host acts (`{"op": "overview-act"}`).
    private func armOverviewMenus() {
        guard overviewOpen, let surface else {
            overviewMenus.uninstall()
            overviewMenus.menus = [:]
            return
        }
        overviewMenus.menus = Self.overviewMenus(for: switcher) { [weak self] action, pane in
            self?.post(["op": "overview-act", "action": action, "pane": pane])
        }
        overviewMenus.install(on: surface)
    }

    static func overviewMenus(for switcher: TerminalNSHSwitcher?,
                              perform: @escaping (String, String) -> Void) -> [String: () -> [UIMenuElement]] {
        guard let tree = switcher?.tree else { return [:] }
        let herdr = tree.mux == "herdr"
        var menus: [String: () -> [UIMenuElement]] = [:]
        for pane in tree.snapshot.panes.keys {
            menus["overview-pane-\(pane)"] = {
                [
                    UIAction(title: String(localized: "Open"), image: UIImage(systemName: "arrow.up.right.square")) { _ in
                        perform("open", pane)
                    },
                    UIAction(title: String(localized: "New Pane"), image: UIImage(systemName: "rectangle.split.2x1")) { _ in
                        perform("new-pane", pane)
                    },
                    UIAction(title: herdr ? String(localized: "Rename tab…") : String(localized: "Rename window…"),
                             image: UIImage(systemName: "pencil")) { _ in
                        perform("rename", pane)
                    },
                    UIAction(title: herdr ? String(localized: "Close pane…") : String(localized: "Kill pane…"),
                             image: UIImage(systemName: "xmark.square"), attributes: .destructive) { _ in
                        perform("kill", pane)
                    },
                ]
            }
        }
        return menus
    }

    /// What the screen told the host: the stage's and the anchors' are
    /// kept here, the rest is the screen's to perform.
    func handle(_ message: [String: Any]) -> TerminalNSHIntent? {
        switch message["ev"] as? String {
        case "handover":
            stage.handover()
            return nil
        case "dialog-anchor":
            // The pill's question hangs from the pill, as SwiftUI's
            // confirmationDialog does (iPad popover, iOS 26 phone sheet).
            if message["name"] as? String == "pill", let surface, let pill = anchors.pill {
                dialogAnchor.arm(surface: surface, rect: pill)
            }
            return nil
        case "neighbours":
            // The panes either side, by the page's order (`switcher.rs`):
            // what the stage's swipe rubber-bands against and switches to.
            stage.setNeighbours(previous: message["previous"] as? String, next: message["next"] as? String)
            return nil
        case "prompt":
            // The overview's rename and new window ask for a name.
            guard let surface, let question = TextPromptQuestion(message) else { return nil }
            NSHTextPrompt.present(question, from: surface) { [weak self] answer in
                self?.surface?.post(answer)
            }
            return nil
        case "overview":
            overviewOpen = message["open"] as? Bool ?? false
            armOverviewMenus()
            stage.overview(open: overviewOpen)
            // Closed: nothing more asked, nothing waited for (B751).
            if !overviewOpen { snapshots?.stopSnapshots() }
            return TerminalNSHIntent(message)
        case "overview-anchor":
            // Where a pane's cell is: the terminal shrinks into the shown
            // pane's, and grows from a picked one's (B658).
            guard let surface, let pane = message["pane"] as? String,
                  let rect = (message["rect"] as? [Any])?.compactMap(NSHHostComponents.number),
                  rect.count == 4 else { return nil }
            stage.overviewAnchor(pane: pane, rect: CGRect(x: rect[0], y: rect[1], width: rect[2], height: rect[3]),
                                 picked: message["picked"] as? Bool ?? false, in: surface)
            return nil
        case "pictures":
            // The overview's pane pictures: the screens the session's
            // terminals already hold, read once, not drawn (B658).
            guard let panes = message["panes"] as? [String] else { return nil }
            let pictures = stage.pictures(of: panes, current: message["current"] as? String)
            _ = post(["op": "pictures", "panes": pictures])
            // And the screens of those never shown, once (B751): the core
            // asks only for panes whose terminal never got its screen, and
            // drops an answer once that pane's live screen has come.
            snapshots?.snapshotPanes(panes)
            return nil
        case "swipe-pictures":
            // The screens of the panes either side, for the strip a swipe
            // uncovers: the terminals the stage already keeps (each pane's
            // on a tmux attach), then a snapshot of each the stage has no
            // screen for (mosh or herdr, or a pane never shown), the same
            // the overview asks for. Each answer comes as its own message.
            guard let panes = message["panes"] as? [String] else { return nil }
            swipePanes = Set(panes)
            let pictures = stage.pictures(of: panes, current: nil)
            swipeRows.merge(pictures) { _, new in new }
            _ = post(["op": "swipe-pictures", "panes": pictures])
            let missing = panes.filter { pictures[$0] == nil }
            if !missing.isEmpty { snapshots?.snapshotPanes(missing) }
            return nil
        case "swipe-hint":
            // Shown once on this device; the terminal leans toward the pane
            // a swipe would go to.
            UserDefaults.standard.set(true, forKey: TerminalNSHSwitcher.hintSeenKey)
            hintSeen = true
            stage.nudge(forward: message["forward"] as? Bool ?? true)
            return nil
        case "anchor":
            guard let name = message["name"] as? String,
                  let rect = (message["rect"] as? [Any])?.compactMap(NSHHostComponents.number),
                  rect.count == 4 else { return nil }
            let frame = CGRect(x: rect[0], y: rect[1], width: rect[2], height: rect[3])
            switch name {
            case "breadcrumb": if anchors.breadcrumb != frame { anchors.breadcrumb = frame }
            case "pill": if anchors.pill != frame { anchors.pill = frame }
            default: break
            }
            return nil
        default:
            guard let intent = TerminalNSHIntent(message) else {
                Log.ui.error("terminal: no intent in \(String(describing: message["ev"]), privacy: .public)")
                return nil
            }
            return intent
        }
    }
}

// MARK: - The intents

/// What the NSH terminal asks for (`ui/src/terminal/mod.rs`'s `Intent`).
enum TerminalNSHIntent: Equatable {
    enum Crumb: String { case session, window, pane }
    enum Panel: String { case cancel, insert, send, settings, retry, confirm }

    /// `transport`: the pill's switch, confirmed on the page's action sheet.
    case back, sidebar, transport, diagnostics, diagnosticsDismiss, repaint
    case crumb(Crumb)
    /// ⌘1–⌘9: the n-th window in the picker's order.
    case window(Int)
    case takeOver, create, install
    case bannerAction, bannerDismiss, noticeAction, openLink
    /// Through a jump host over SSH: mosh from now on, its UDP on this route.
    case jumpRoute(JumpMoshRoute)
    case chip(String)
    case arrow(String)
    case scroll(String)
    case keyboard, mic, image, imagePaste, imageCamera
    case imageSent(String)
    /// The pane overview opened (closed).
    case overview(Bool)
    /// The pane page's: switch to a pane, split its window, rename the
    /// window, kill a pane.
    case selectPane(String)
    case newPane(String)
    case renameWindow(String, String)
    case killPane(String)
    case dictation(Panel)
    case attachment(Panel)
    case preview(Panel)
    case reconnect, switchHost, jumpAgent(String, String), returnPrevious, returnDismiss, hostSetup, scrollToBottom, find
    case sendText(String)
    case dictationEdit(String)
    case dictationEngine(String)
    case dictationFallbackApple, dictationOpenModels, dictationResume, dictationTapEdit
    case micHoldStart, micHoldFinish, micHoldCancel
    case voiceSendReturn, voiceNoticeDismiss

    init?(_ message: [String: Any]) {
        guard let ev = message["ev"] as? String else { return nil }
        let panel = (message["action"] as? String).flatMap(Panel.init(rawValue:))
        switch ev {
        case "back": self = .back
        case "sidebar": self = .sidebar
        case "switch-transport": self = .transport
        case "diagnostics": self = .diagnostics
        case "diagnostics-dismiss": self = .diagnosticsDismiss
        case "repaint": self = .repaint
        case "crumb":
            guard let crumb = (message["crumb"] as? String).flatMap(Crumb.init(rawValue:)) else { return nil }
            self = .crumb(crumb)
        case "window":
            guard let number = (message["number"] as? NSNumber)?.intValue, (1...9).contains(number) else { return nil }
            self = .window(number)
        case "take-over": self = .takeOver
        case "create": self = .create
        case "install": self = .install
        case "banner-action": self = .bannerAction
        case "banner-dismiss": self = .bannerDismiss
        case "notice-action": self = .noticeAction
        case "jump-route":
            guard let route = (message["route"] as? String).flatMap(JumpMoshRoute.init(rawValue:)),
                  route != .ssh else { return nil }
            self = .jumpRoute(route)
        case "open-link": self = .openLink
        case "chip":
            guard let id = message["id"] as? String else { return nil }
            self = .chip(id)
        case "arrow", "scroll":
            guard let dir = message["dir"] as? String,
                  ["up", "down", "left", "right"].contains(dir) else { return nil }
            self = ev == "arrow" ? .arrow(dir) : .scroll(dir)
        case "keyboard": self = .keyboard
        case "mic": self = .mic
        case "mic-hold":
            switch message["action"] as? String {
            case "start": self = .micHoldStart
            case "finish": self = .micHoldFinish
            case "cancel": self = .micHoldCancel
            default: return nil
            }
        case "image": self = .image
        case "image-paste": self = .imagePaste
        case "image-camera": self = .imageCamera
        case "image-sent":
            guard let id = message["id"] as? String else { return nil }
            self = .imageSent(id)
        case "dictation":
            guard let panel else { return nil }
            self = .dictation(panel)
        case "attachment":
            guard let panel else { return nil }
            self = .attachment(panel)
        case "preview":
            guard let panel else { return nil }
            self = .preview(panel)
        case "overview":
            self = .overview(message["open"] as? Bool ?? false)
        case "select-pane", "kill-pane":
            guard let id = message["id"] as? String else { return nil }
            self = ev == "select-pane" ? .selectPane(id) : .killPane(id)
        case "new-pane":
            guard let window = message["window"] as? String else { return nil }
            self = .newPane(window)
        case "rename-window":
            guard let id = message["id"] as? String, let name = message["name"] as? String else { return nil }
            self = .renameWindow(id, name)
        case "reconnect": self = .reconnect
        case "switch-host": self = .switchHost
        case "jump-agent":
            guard let connection = message["connection"] as? String,
                  let pane = message["pane"] as? String else { return nil }
            self = .jumpAgent(connection, pane)
        case "return-previous": self = .returnPrevious
        case "return-dismiss": self = .returnDismiss
        case "host-setup": self = .hostSetup
        case "scroll-to-bottom": self = .scrollToBottom
        case "find": self = .find
        case "send-text":
            guard let text = message["text"] as? String else { return nil }
            self = .sendText(text)
        case "dictation-edit":
            guard let text = message["text"] as? String else { return nil }
            self = .dictationEdit(text)
        case "dictation-engine":
            guard let id = message["id"] as? String else { return nil }
            self = .dictationEngine(id)
        case "dictation-fallback-apple": self = .dictationFallbackApple
        case "dictation-open-models": self = .dictationOpenModels
        case "dictation-resume": self = .dictationResume
        case "dictation-tap-edit": self = .dictationTapEdit
        case "voice-send-return": self = .voiceSendReturn
        case "voice-notice-dismiss": self = .voiceNoticeDismiss
        default: return nil
        }
    }
}

// MARK: - The swipe's panes

/// The session's panes a sideways swipe walks (`ui/src/terminal/model.rs`'s
/// `Switcher`): `{"op": "switcher", "tree": {…} | null, "hintSeen": bool}`.
/// The tree is the live controller's, whole for the active session (the
/// breadcrumb's is trimmed to the active pane); none while the breadcrumb
/// has no live plan: a reconnect's kept tree isn't swiped through.
struct TerminalNSHSwitcher: Equatable {
    struct RemoteAgent: Equatable {
        var connection: String
        var host: String
        var pane: String
        var title: String
        var agent: String
        var state: String
        var since: Double?
        var path: String?
        var windowIndex: Int?
        var session: String
        var summary: String?

        var json: [String: Any] {
            var json: [String: Any] = [
                "connection": connection,
                "host": host,
                "pane": pane,
                "title": title,
                "agent": agent,
                "state": state,
                "session": session,
            ]
            if let since { json["since"] = since }
            if let path { json["path"] = path }
            if let windowIndex { json["windowIndex"] = windowIndex }
            if let summary, !summary.isEmpty { json["summary"] = summary }
            return json
        }
    }

    var tree: BreadcrumbPlan.Tree?
    var hintSeen = false
    var remoteAgents: [RemoteAgent] = []

    /// Where the hint's once-on-this-device is kept.
    static let hintSeenKey = "MoshpitPaneSwipeHintSeen"

    /// `snapshot`'s active session, its windows and their panes, and their
    /// stamps, in the breadcrumb tree's shape.
    static func tree(snapshot: TmuxSnapshot, hooks: [String: AgentHook], mux: String) -> BreadcrumbPlan.Tree? {
        guard let session = snapshot.activeSessionId else { return nil }
        var trimmed = snapshot
        trimmed.windows = snapshot.windows.filter { $0.value.sessionId == session }
        trimmed.panes = snapshot.panes.filter { trimmed.windows[$0.value.windowId] != nil }
        let kept = hooks.filter { trimmed.panes[$0.key] != nil }
        return BreadcrumbPlan.Tree(mux: mux, attached: snapshot.isAttached, snapshot: trimmed, hooks: kept)
    }

    var message: [String: Any] {
        [
            "op": "switcher",
            "tree": tree?.json ?? NSNull(),
            "hintSeen": hintSeen,
            "remoteAgents": remoteAgents.map(\.json),
        ]
    }
}

// MARK: - mosh's counters

/// Connection health & mosh live counters while the page shows them, hung
/// from the pill (`ui/src/terminal/model.rs`'s `Diagnostics`).
struct TerminalNSHDiagnostics: Equatable {
    var shown = false
    var counters: MoshDiagnostics?
    var mosh = true
    var state: TransportConnState = .live
    var pill: TransportPillKind = .ssh
    var srtt: Int? = nil
    var connectedAt: Int? = nil
    var canSwitch = false
    var canSetup = false
    var canReconnect = false
    var switchingTo: TransportPillKind? = nil

    var message: [String: Any] {
        var message: [String: Any] = ["op": "diagnostics", "shown": shown]
        guard shown else { return message }
        message["mosh"] = mosh
        message["state"] = TerminalNSHChrome.state(state)
        message["pill"] = TerminalNSHChrome.pill(pill)
        if let srtt { message["srtt"] = srtt }
        if let connectedAt { message["connectedAt"] = connectedAt }
        message["canSwitch"] = canSwitch
        message["canSetup"] = canSetup
        message["canReconnect"] = canReconnect
        if let switchingTo { message["switchingTo"] = TerminalNSHChrome.pill(switchingTo) }
        if let d = counters {
            message["counters"] = [
                "datagrams": d.datagramsReceived,
                "applied": d.appliedHostNum,
                "parseFails": d.parseFailures,
                "gaps": d.gapEvents,
                "sent": d.packetsSent,
                "user": d.lastUserNum,
                "acked": d.serverAckedUserNum,
                "channel": d.channelState,
                "held": d.inputHeld,
            ] as [String: Any]
        } else {
            message["counters"] = NSNull()
        }
        return message
    }
}

// MARK: - What the chrome shows

/// Everything the NSH terminal draws but the shortcut bar and the panels,
/// as ``TerminalScreen`` reads it from its session (`ui/src/terminal/
/// model.rs`'s `Chrome`): `{"op": "chrome", …}`.
/// What the page's stage shows and whether the change is a protocol
/// switch's (at once): one value, so the two never come apart.
struct StageShown: Equatable {
    var target: TerminalNSHStage.Target?
    var instant: Bool
}

struct TerminalNSHChrome: Equatable {
    var name = ""
    var user = ""
    var host = ""
    var port = 22
    var mosh = false
    /// Through a jump host over SSH: the pill has no transport to switch to.
    var jump = false
    /// Through a jump host with mosh's UDP on a route of its own: the pill
    /// and the banner offer a normal switch to SSH.
    var jumpMosh = false
    /// Saved as mosh, dialled over SSH through a jump host: the terminal
    /// says so once.
    var jumpSsh = false
    var mux: Multiplexer = .none
    var sidebar = false
    var pill: TransportPillKind = .ssh
    var state: TransportConnState = .connecting
    var crumbs: Crumbs?
    var cover = Cover()
    var content: Content = .none
    var empty: Empty?
    var banner: Banner?
    var notice: Notice?
    var link: String?
    var compact = false
    /// A protocol switch is under way: nothing on the page moves
    /// (`ui/src/terminal/model.rs`'s `Chrome.still`).
    var still = false
    /// What lies outside the shown terminal's grid when it isn't the
    /// theme's background, `#RRGGBB` (B496): the page's ground and bar
    /// strip take it, as the margins do (B495).
    var ground: String?
    /// Another host has an agent waiting (`Needs you`).
    var otherAttention = false
    /// Agents waiting for attention in other panes or other hosts.
    var otherAttentionCount = 0
    /// Agents currently working in other panes or other hosts.
    var otherWorking = 0
    /// Tapping the transport pill opens the unified connection health card.
    var healthCard = false
    /// The terminal is scrolled up into scrollback history.
    var scrolledUp = false
    /// Transient voice safety notice (B676 Send -> Insert downgrade).
    var voiceNotice: String?
    /// Previous focus shown in the floating Ping-Pong return strip.
    var returnTarget: ReturnTarget?
    /// Optimistic protocol target while switching transports (`"mosh"` / `"ssh"`).
    var switchingTo: TransportPillKind? = nil

    struct ReturnTarget: Equatable {
        var connection: String
        var host: String
        var pane: String?
        var label: String
    }

    struct Crumbs: Equatable {
        var plan: BreadcrumbPlan
        var sessionIcon: String
        var windowIcon: String
        /// The live tree's (else the remembered one, dimmed and inert).
        var live: Bool
    }

    /// No poster (B657): a first connect has no cover.
    enum CoverKind: String { case none, veil, follow, paneFollow = "panefollow" }

    struct Cover: Equatable {
        var kind: CoverKind = .none
        var state: TransportConnState = .connecting
        var ended = false
        var owner: String?
        var touches = false
    }

    enum Content: String { case none, terminal, blank, empty }

    struct Empty: Equatable {
        var mux: Multiplexer
        var missing: Bool
        /// The host has the answer already (the binary known missing, the
        /// server said it has no session or no server): the screen shows it
        /// at once instead of waiting out the attach's seconds first (the
        /// SwiftUI view's `startsSettled`).
        var settled = false
    }

    enum Banner: Equatable {
        /// `typed`: what was typed waits for mosh-server (B854); `route`:
        /// through a jump host on a UDP route of its own (`direct`,
        /// `viaJump`), for the banner to name the end to check; `ports`:
        /// the UDP range, as Settings says it.
        case returnPath(typed: Bool, route: String? = nil, ports: String = "")
        case roam(srtt: Double?, history: [Double])
        /// `installing`: the host is installing what's missing; the screen
        /// reconnects on its own once it's in (``TerminalScreen``'s watch).
        case degrade(DegradeNotice.Missing, installing: Bool = false)
    }

    struct Notice: Equatable {
        var text: String
        var action: String?
    }

    var message: [String: Any] {
        var message: [String: Any] = [
            "op": "chrome",
            "name": name,
            "user": user,
            "host": host,
            "port": port,
            "mosh": mosh,
            "jump": jump,
            "jumpMosh": jumpMosh,
            "jumpSsh": jumpSsh,
            "mux": mux.rawValue,
            "sidebar": sidebar,
            "pill": Self.pill(pill),
            "state": Self.state(state),
            "cover": coverJSON,
            "content": content.rawValue,
            "compact": compact,
            "still": still,
            "otherAttention": otherAttention,
            "otherAttentionCount": otherAttentionCount,
            "otherWorking": otherWorking,
            "healthCard": healthCard,
            "scrolledUp": scrolledUp,
        ]
        if let ground { message["ground"] = ground }
        if let voiceNotice { message["voiceNotice"] = voiceNotice }
        if let returnTarget {
            var json: [String: Any] = [
                "connection": returnTarget.connection,
                "host": returnTarget.host,
                "label": returnTarget.label,
            ]
            if let pane = returnTarget.pane { json["pane"] = pane }
            message["returnTarget"] = json
        }
        if let crumbs { message["crumbs"] = Self.json(crumbs) }
        if let empty {
            let words = empty.mux.words
            message["empty"] = [
                "mux": empty.mux.rawValue,
                "missing": empty.missing,
                "settled": empty.settled,
                "session": words.session,
                "sessionLower": words.sessionLower,
                "sessionsLower": words.sessionsLower,
            ] as [String: Any]
        }
        if let banner { message["banner"] = Self.json(banner) }
        if let notice {
            var json: [String: Any] = ["text": notice.text]
            if let action = notice.action { json["action"] = action }
            message["notice"] = json
        }
        if let link { message["link"] = link }
        if let switchingTo { message["switchingTo"] = Self.pill(switchingTo) }
        return message
    }

    private var coverJSON: [String: Any] {
        var json: [String: Any] = [
            "kind": cover.kind.rawValue,
            "state": Self.state(cover.state),
            "ended": cover.ended,
            "touches": cover.touches,
        ]
        if let owner = cover.owner { json["owner"] = owner }
        return json
    }

    static func pill(_ kind: TransportPillKind) -> String {
        switch kind {
        case .ssh: "ssh"
        case .mosh: "mosh"
        case .moshRoaming: "moshRoaming"
        }
    }

    static func state(_ state: TransportConnState) -> String {
        switch state {
        case .live: "live"
        case .connecting: "connecting"
        case .reconnecting: "reconnecting"
        case .offline: "offline"
        }
    }

    static func json(_ crumbs: Crumbs) -> [String: Any] {
        let plan = crumbs.plan
        var json: [String: Any] = [
            "session": plan.sessionTitle,
            "squeezable": plan.sessionSqueezable,
            "window": plan.windowTitle,
            "sessionIcon": crumbs.sessionIcon,
            "windowIcon": crumbs.windowIcon,
            "live": crumbs.live,
        ]
        if let tree = plan.tree { json["tree"] = tree.json }
        if let pane = plan.paneTitle {
            json["pane"] = pane
            // What VoiceOver reads: the title and what the dot means.
            json["paneLabel"] = plan.paneSignal.map {
                "\(pane), \(agentSignalWords(signal: $0, locale: NSHScreenParams.locale))"
            } ?? pane
        }
        if let signal = plan.paneSignal {
            json["signal"] = switch signal {
            case .attention: "attention"
            case .working: "working"
            case .done: "done"
            }
        }
        return json
    }

    static func json(_ banner: Banner) -> [String: Any] {
        switch banner {
        case .returnPath(let typed, let route, let ports):
            var json: [String: Any] = ["kind": "returnPath", "typed": typed]
            if let route { json["route"] = route; json["ports"] = ports }
            return json
        case .roam(let srtt, let history):
            var json: [String: Any] = ["kind": "roam", "history": history]
            if let srtt { json["srtt"] = srtt }
            return json
        case .degrade(let missing, let installing):
            let name = switch missing {
            case .tmux: "tmux"
            case .herdr: "herdr"
            case .moshServer: "moshServer"
            }
            return ["kind": "degrade", "missing": name, "installing": installing]
        }
    }
}

/// What asks a session's multiplexer for the screens of panes the phone
/// doesn't show, for the overview's pictures (B751): tmux's control (one
/// `capture-pane -e` each) or herdr's (`pane read --format ansi`). Never fed
/// to a pane. The rows come with their colours as escape sequences: the
/// swipe's peek draws them (``CoreTerminalView/picture(of:size:)``), the
/// screen's text pictures take them ``PaneSnapshotText/plain(_:)``.
@MainActor
protocol PaneSnapshotting: AnyObject {
    var onPaneSnapshot: ((String, [String]) -> Void)? { get set }
    func snapshotPanes(_ panes: [String])
    func stopSnapshots()
}

/// A snapshot's rows as text: its escape sequences out (SGR, an OSC 8
/// link's, any other CSI, OSC or two-byte escape).
enum PaneSnapshotText {
    nonisolated static func plain(_ rows: [String]) -> [String] {
        rows.map(plain)
    }

    /// `row`'s text: its escapes left out, and the blanks after its last
    /// character (a snapshot's row runs to the pane's edge).
    nonisolated static func plain(_ row: String) -> String {
        guard row.contains("\u{1B}") else { return trimmed(row) }
        var out = String.UnicodeScalarView()
        var scalars = row.unicodeScalars.makeIterator()
        while let s = scalars.next() {
            guard s == "\u{1B}" else {
                out.append(s)
                continue
            }
            switch scalars.next() {
            case "["?:
                // CSI: parameters and intermediates up to a final byte.
                while let c = scalars.next(), !(0x40...0x7E).contains(c.value) {}
            case "]"?:
                // OSC: up to BEL or ST (ESC \).
                while let c = scalars.next() {
                    if c == "\u{07}" { break }
                    if c == "\u{1B}" { _ = scalars.next(); break }
                }
            default:
                break
            }
        }
        return trimmed(String(out))
    }

    private nonisolated static func trimmed(_ row: String) -> String {
        guard row.last == " " else { return row }
        return String(row[..<(row.lastIndex { $0 != " " }.map { row.index(after: $0) } ?? row.startIndex)])
    }
}

extension RustTmuxController: PaneSnapshotting {}
extension RustHerdrController: PaneSnapshotting {}

/// Measures actual keyboard overlap against the NSH surface on `didChangeFrame`,
/// `didHide`, foreground return, and geometry/orientation changes. Normal keyboard
/// show/hide keeps `nil` so NSH's native `LayoutCurve::Keyboard` spring remains
/// untouched.
@MainActor
final class TerminalKeyboardInsetMonitor {
    @MainActor
    private final class GuideProbeView: UIView {
        var onLayout: (() -> Void)?

        override func layoutSubviews() {
            super.layoutSubviews()
            onLayout?()
        }
    }

    private weak var surface: UIView?
    private nonisolated(unsafe) var probe: GuideProbeView?
    private nonisolated(unsafe) var tokens: [NSObjectProtocol] = []
    private nonisolated(unsafe) var settleTask: DispatchWorkItem?
    private nonisolated(unsafe) var foregroundTasks: [DispatchWorkItem] = []
    private var lastScreenFrame: CGRect?
    private var keyboardVisible = false
    private var currentInset: Double? = nil
    private var lastRotationAt: CFTimeInterval = 0
    private let hostProvider: (@MainActor () -> UIView?)?
    private let guideOverlapProvider: (@MainActor () -> CGFloat?)?
    private let onInsetChange: (Double?) -> Void

    init(
        surface: UIView,
        hostProvider: (@MainActor () -> UIView?)? = nil,
        guideOverlapProvider: (@MainActor () -> CGFloat?)? = nil,
        onInsetChange: @escaping (Double?) -> Void
    ) {
        self.surface = surface
        self.hostProvider = hostProvider
        self.guideOverlapProvider = guideOverlapProvider
        self.onInsetChange = onInsetChange

        let guide = surface.keyboardLayoutGuide
        guide.usesBottomSafeArea = false
        let probe = GuideProbeView()
        probe.translatesAutoresizingMaskIntoConstraints = false
        probe.isHidden = true
        probe.isUserInteractionEnabled = false
        probe.isAccessibilityElement = false
        probe.accessibilityElementsHidden = true
        probe.onLayout = { [weak self] in
            self?.reconcileGuideLayout()
        }
        surface.addSubview(probe)
        let top = probe.topAnchor.constraint(equalTo: guide.topAnchor)
        top.priority = UILayoutPriority(999)
        let bottom = probe.bottomAnchor.constraint(equalTo: surface.bottomAnchor)
        bottom.priority = UILayoutPriority(999)
        let leading = probe.leadingAnchor.constraint(equalTo: surface.leadingAnchor)
        let width = probe.widthAnchor.constraint(equalToConstant: 0)
        width.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([top, bottom, leading, width])
        self.probe = probe

        let center = NotificationCenter.default
        tokens.append(center.addObserver(
            forName: UIResponder.keyboardWillChangeFrameNotification, object: nil, queue: nil
        ) { [weak self] note in
            MainActor.assumeIsolated { self?.handleWillChange(note) }
        })
        tokens.append(center.addObserver(
            forName: UIResponder.keyboardDidChangeFrameNotification, object: nil, queue: nil
        ) { [weak self] note in
            MainActor.assumeIsolated { self?.handleDidChange(note) }
        })
        tokens.append(center.addObserver(
            forName: UIResponder.keyboardWillHideNotification, object: nil, queue: nil
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.handleWillHide() }
        })
        tokens.append(center.addObserver(
            forName: UIResponder.keyboardDidHideNotification, object: nil, queue: nil
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.handleDidHide() }
        })
        tokens.append(center.addObserver(
            forName: UIApplication.didBecomeActiveNotification, object: nil, queue: nil
        ) { [weak self] _ in
            if Thread.isMainThread {
                MainActor.assumeIsolated { self?.noteAppBecameActive() }
            } else {
                DispatchQueue.main.async {
                    MainActor.assumeIsolated { self?.noteAppBecameActive() }
                }
            }
        })

        let initialGuide = liveGuideOverlap(in: surface, refreshLayout: false)
        let initialHost = liveHostOverlap(in: surface)
        let initialLive = max(initialGuide ?? 0, initialHost ?? 0)
        if initialLive > 1 {
            keyboardVisible = true
            emit(Double(initialLive))
        }
    }

    func invalidate() {
        settleTask?.cancel()
        settleTask = nil
        cancelForegroundTasks()
        let center = NotificationCenter.default
        for token in tokens {
            center.removeObserver(token)
        }
        tokens.removeAll()
        probe?.onLayout = nil
        probe?.removeFromSuperview()
        probe = nil
    }

    deinit {
        settleTask?.cancel()
        for task in foregroundTasks { task.cancel() }
        for token in tokens {
            NotificationCenter.default.removeObserver(token)
        }
        if let probe {
            if Thread.isMainThread {
                MainActor.assumeIsolated {
                    probe.onLayout = nil
                    probe.removeFromSuperview()
                }
            } else {
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        probe.onLayout = nil
                        probe.removeFromSuperview()
                    }
                }
            }
        }
    }

    private func emit(_ next: Double?) {
        currentInset = next
        onInsetChange(next)
    }

    private func cancelForegroundTasks() {
        for task in foregroundTasks { task.cancel() }
        foregroundTasks.removeAll()
    }

    /// Overlap (in points) of a screen-coordinate keyboard frame with `surface`.
    static func overlap(screenFrame: CGRect, in surface: UIView) -> CGFloat {
        guard let space = surface.window?.windowScene?.screen.coordinateSpace else { return 0 }
        let frame = surface.convert(screenFrame, from: space)
        let bounds = surface.bounds
        let overlaps = frame.origin.x < bounds.size.width && frame.origin.x + frame.size.width > 0
        guard overlaps else { return 0 }
        return min(bounds.size.height, max(0, bounds.size.height - frame.origin.y))
    }

    private func liveGuideOverlap(in surface: UIView, refreshLayout: Bool) -> CGFloat? {
        if let guideOverlapProvider {
            return guideOverlapProvider()
        }
        guard surface.window != nil, surface.bounds.height > 0 else { return nil }
        if refreshLayout {
            surface.layoutIfNeeded()
        }
        let guideFrame = surface.keyboardLayoutGuide.layoutFrame
        let probeFrame = probe?.frame ?? .zero
        let guideOverlap: CGFloat = if guideFrame.width > 0 && guideFrame.height > 0 {
            min(surface.bounds.height, max(0, surface.bounds.maxY - guideFrame.minY))
        } else {
            0
        }
        let probeOverlap = min(surface.bounds.height, max(0, probeFrame.height))
        let overlap = max(guideOverlap, probeOverlap)
        if overlap > 1 {
            return overlap
        }
        if guideFrame.width > 0 || guideFrame.maxY > 0 || probeFrame.maxY > 0 {
            return 0
        }
        return nil
    }

    private func liveHostOverlap(in surface: UIView) -> CGFloat? {
        guard surface.window != nil, surface.bounds.height > 0 else { return nil }
        let detectedHost: UIView? = if let hostProvider {
            hostProvider()
        } else {
            NSHKeyboardAlign.keyboardHost()
        }
        guard let host = detectedHost,
              !host.isHidden, host.alpha > 0.01,
              host.window?.isHidden == false,
              let space = host.window?.screen.coordinateSpace
        else { return nil }
        return Self.overlap(screenFrame: host.convert(host.bounds, to: space), in: surface)
    }

    private func handleWillChange(_ note: Notification) {
        cancelForegroundTasks()
        let wasVisible = keyboardVisible
        var isShowing = false
        if let end = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue)?.cgRectValue {
            lastScreenFrame = end
            let overlaps = surface.map { Self.overlap(screenFrame: end, in: $0) > 1 } ?? (end.height > 1)
            keyboardVisible = overlaps
            isShowing = !wasVisible && overlaps
        }
        if isShowing || CACurrentMediaTime() - lastRotationAt > 0.6 {
            emit(nil)
        }
    }

    private func handleDidChange(_ note: Notification) {
        guard let surface else { return }
        if let end = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue)?.cgRectValue {
            lastScreenFrame = end
            let measured = Self.overlap(screenFrame: end, in: surface)
            keyboardVisible = measured > 1
            if keyboardVisible {
                cancelForegroundTasks()
            }
            if CACurrentMediaTime() - lastRotationAt <= 0.8 {
                emit(Double(measured))
            } else if let current = currentInset, abs(Double(measured) - current) > 1 {
                emit(Double(measured))
            }
        }
    }

    private func handleWillHide() {
        cancelForegroundTasks()
        if CACurrentMediaTime() - lastRotationAt > 0.6 {
            emit(nil)
        }
    }

    private func handleDidHide() {
        cancelForegroundTasks()
        keyboardVisible = false
        lastScreenFrame = nil
        emit(nil)
    }

    func noteGeometryChanged() {
        lastRotationAt = CACurrentMediaTime()
        reconcileOverlap()
        settleTask?.cancel()
        let work = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated { self?.reconcileOverlap() }
        }
        settleTask = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15, execute: work)
    }

    func noteAppBecameActive() {
        cancelForegroundTasks()
        reconcileOverlap(allowFallback: false)
        for delay in [0.15, 0.5] {
            let work = DispatchWorkItem { [weak self] in
                MainActor.assumeIsolated { self?.reconcileOverlap(allowFallback: false) }
            }
            foregroundTasks.append(work)
            DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
        }
    }

    func reconcileGuideLayout() {
        guard let surface, surface.window != nil, surface.bounds.height > 0 else { return }
        guard let current = currentInset else { return }
        guard let guideOverlap = liveGuideOverlap(in: surface, refreshLayout: false) else { return }
        let measured = Double(guideOverlap)
        if abs(measured - current) > 1 {
            keyboardVisible = measured > 1
            if !keyboardVisible {
                lastScreenFrame = nil
            }
            emit(measured)
        }
    }

    private func reconcileOverlap(allowFallback: Bool = true) {
        guard let surface, surface.window != nil, surface.bounds.height > 0 else { return }
        let guideOverlap = liveGuideOverlap(in: surface, refreshLayout: true)
        let hostOverlap = liveHostOverlap(in: surface)

        let liveVisible = max(guideOverlap ?? 0, hostOverlap ?? 0)
        if liveVisible > 1 {
            keyboardVisible = true
            emit(Double(liveVisible))
            return
        }

        if guideOverlap != nil || hostOverlap != nil {
            keyboardVisible = false
            lastScreenFrame = nil
            emit(0)
            return
        }

        if allowFallback, keyboardVisible, let lastScreenFrame {
            let measured = Self.overlap(screenFrame: lastScreenFrame, in: surface)
            if measured <= 1 {
                keyboardVisible = false
                self.lastScreenFrame = nil
                emit(0)
            } else {
                emit(Double(measured))
            }
            return
        }

        if !keyboardVisible {
            lastScreenFrame = nil
            emit(0)
        }
    }
}
