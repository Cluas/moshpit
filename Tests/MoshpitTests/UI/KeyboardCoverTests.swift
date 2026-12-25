import Foundation
import Testing
import UIKit
@testable import Moshpit

/// The keyboard cover's two decisions: is this move worth hiding, and when
/// has it been hidden long enough?
///
/// It exists because a resize makes the REMOTE app redraw, and we would
/// otherwise paint the half-erased screen it goes through (measured against a
/// real Claude Code pane: tmux's own copy loses its footer for ~50ms). Hiding
/// that is worth a beat of frozen picture. Hiding NOTHING is not — switching
/// input method fires the same notification with an identical frame, and
/// covering it just makes the switch feel slow. And the beat must not end
/// before the resize it hides, nor last as long as a pane keeps printing.
/// Serialized: the timing tests sleep, and run best one at a time.
@Suite("keyboard cover", .serialized)
@MainActor
struct KeyboardCoverTests {

    private static let font = UIFont.monospacedSystemFont(ofSize: 12, weight: .regular)

    /// A terminal filling 320×480 (the core's view).
    private func makeTerminal() -> CoreTerminalView {
        let cell = TerminalCellGeometry.measuredCell(font: Self.font, scale: UITraitCollection.current.displayScale)
        return TerminalSurfaces.make(font: Self.font, grid: TerminalGrid(cols: Int(320 / cell.width),
                                                                          rows: Int(480 / cell.height)))
    }

    private func makeCoordinator() -> CoreTerminalHost.Coordinator {
        let coordinator = CoreTerminalHost.Coordinator()
        let terminal = makeTerminal()
        let container = TerminalHostContainer(frame: CGRect(x: 0, y: 0, width: 320, height: 480))
        container.host(terminal)
        container.layoutSubviews()
        coordinator.attach(terminal)
        coordinator.hostContainer = container
        // The notification handler ignores a terminal with no window that is
        // not first responder; a hosted one in a window passes.
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 320, height: 800))
        window.addSubview(container)
        return coordinator
    }

    private func post(begin: CGRect, end: CGRect) {
        NotificationCenter.default.post(
            name: UIResponder.keyboardWillChangeFrameNotification, object: nil,
            userInfo: [
                UIResponder.keyboardFrameBeginUserInfoKey: NSValue(cgRect: begin),
                UIResponder.keyboardFrameEndUserInfoKey: NSValue(cgRect: end),
                UIResponder.keyboardAnimationDurationUserInfoKey: 0.25,
                UIResponder.keyboardAnimationCurveUserInfoKey: 7,
            ])
    }

    @Test("An input-method switch — same frame both ends — is not covered")
    func sameFrameIsNotCovered() {
        let coordinator = makeCoordinator()
        let up = CGRect(x: 0, y: 500, width: 320, height: 300)
        post(begin: up, end: up)
        #expect(coordinator.coverRequests == 0,
                "covering a move that changes nothing just makes it feel slow")
    }

    @Test("A keyboard actually arriving is covered")
    func realMoveIsCovered() {
        let coordinator = makeCoordinator()
        post(begin: CGRect(x: 0, y: 800, width: 320, height: 300),
             end: CGRect(x: 0, y: 500, width: 320, height: 300))
        #expect(coordinator.coverRequests == 1)
    }

    // MARK: - Live Rust preview during keyboard transitions

    private func makeHostedPane() -> (CoreTerminalHost.Coordinator, TerminalHostContainer, CoreTerminalView) {
        let coordinator = CoreTerminalHost.Coordinator()
        let terminal = makeTerminal()
        let container = TerminalHostContainer(frame: CGRect(x: 0, y: 0, width: 320, height: 480))
        container.host(terminal)
        container.layoutSubviews()
        coordinator.attach(terminal)
        coordinator.hostContainer = container
        return (coordinator, container, terminal)
    }

    @Test("Keyboard transition uses live Metal preview with zero static cover subviews and starts remote resize early")
    func keyboardMoveUsesLivePreviewAndEagerRemoteResize() {
        let (coordinator, container, terminal) = makeHostedPane()
        let initialGrid = terminal.grid
        var deferredSizes: [(Int, Int)] = []
        coordinator.shouldDeferResize = { cols, rows in
            deferredSizes.append((cols, rows))
            return true
        }

        coordinator.lockFrame(for: 0.25)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 300
        container.layoutIfNeeded()

        let extraSubviews = container.subviews.filter { $0 !== terminal }
        let previewActive = terminal.isPreviewingResize
        let gridDuringMove = terminal.grid
        let earlyRequests = deferredSizes.count
        #expect(extraSubviews.isEmpty)
        #expect(previewActive)
        #expect(gridDuringMove == initialGrid)
        #expect(earlyRequests == 1)
    }

    @Test("Plain resize commits authoritative grid and clears preview when keyboard transition unlocks")
    func unlockCommitsAuthoritativeGrid() {
        let (coordinator, container, terminal) = makeHostedPane()
        let initialRows = terminal.grid.rows

        coordinator.lockFrame(for: 10)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 300
        container.layoutIfNeeded()

        let previewDuringMove = terminal.isPreviewingResize
        let rowsDuringMove = terminal.grid.rows
        #expect(previewDuringMove)
        #expect(rowsDuringMove == initialRows)

        coordinator.unlockFrame()
        let previewAfterUnlock = terminal.isPreviewingResize
        let settledRows = terminal.grid.rows
        #expect(!previewAfterUnlock)
        #expect(settledRows < initialRows)
    }

    @Test("Over a resize held for its repaint, preview stays live until applyDeferredResize lands")
    func heldResizeExitsPreviewOnApplyDeferredResize() {
        let (coordinator, container, terminal) = makeHostedPane()
        let initialRows = terminal.grid.rows
        coordinator.shouldDeferResize = { _, _ in true }

        coordinator.lockFrame(for: 10)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 300
        container.layoutIfNeeded()
        coordinator.unlockFrame()

        let previewBeforeCapture = terminal.isPreviewingResize
        let rowsBeforeCapture = terminal.grid.rows
        #expect(previewBeforeCapture)
        #expect(rowsBeforeCapture == initialRows)

        coordinator.applyDeferredResize()
        let previewAfterCapture = terminal.isPreviewingResize
        let settledRows = terminal.grid.rows
        let settledFrame = terminal.frame.size
        let targetSize = container.bounds.size
        #expect(!previewAfterCapture)
        #expect(settledRows < initialRows)
        #expect(settledFrame == targetSize)
    }

    @Test("keyboardPushDistance keeps full screen bottom anchored and leaves upper prompts still")
    func pushDistanceGeometry() {
        let fullPush = CoreTerminalView.keyboardPushDistance(
            contentBottomY: 480, fromHeight: 480, toHeight: 300)
        let upperPromptPush = CoreTerminalView.keyboardPushDistance(
            contentBottomY: 96, fromHeight: 480, toHeight: 300)
        let midContentPush = CoreTerminalView.keyboardPushDistance(
            contentBottomY: 360, fromHeight: 480, toHeight: 300)
        let growPush = CoreTerminalView.keyboardPushDistance(
            contentBottomY: 300, fromHeight: 300, toHeight: 480)
        #expect(fullPush == 180)
        #expect(upperPromptPush == 0)
        #expect(midContentPush == 60)
        #expect(growPush == 0)
    }

    @Test("Expanding keyboard preserves pre-keyboard canvas height and slides content upward")
    func expandSlidesPreKeyboardCanvasUp() {
        let (coordinator, container, terminal) = makeHostedPane()
        let rowCount = terminal.rows.gridRows
        let cursorText = String(repeating: "\r\n", count: max(0, rowCount - 1)) + "prompt> "
        terminal.feed(Data(cursorText.utf8))
        let ready = terminal.settle { $0.contentBottomY > 300 }
        #expect(ready)
        let bottomBefore = terminal.contentBottomY

        coordinator.lockFrame(for: 0.25)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 300
        container.layoutIfNeeded()

        let expectedPush = CoreTerminalView.keyboardPushDistance(
            contentBottomY: bottomBefore, fromHeight: 480, toHeight: 300)
        let canvasHeightDuringMove = terminal.bounds.height
        let centerYDuringMove = terminal.center.y
        let previewActive = terminal.isPreviewingResize
        #expect(expectedPush > 0)
        #expect(previewActive)
        #expect(canvasHeightDuringMove == 480)
        #expect(abs(centerYDuringMove - (240 - expectedPush)) < 1)

        coordinator.unlockFrame()
        let settledHeight = terminal.bounds.height
        let settledCenterY = terminal.center.y
        #expect(settledHeight == 300)
        #expect(settledCenterY == 150)
    }

    @Test("Dismissing keyboard expands preview height and returns center to rest")
    func dismissPullsHistoryIntoExpandedPreview() {
        let (coordinator, container, terminal) = makeHostedPane()
        container.frame.size.height = 300
        container.layoutIfNeeded()

        coordinator.lockFrame(for: 0.25)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 480
        container.layoutIfNeeded()

        let heightDuringMove = terminal.bounds.height
        let previewDuringMove = terminal.isPreviewingResize
        let centerYDuringMove = terminal.center.y
        #expect(previewDuringMove)
        #expect(heightDuringMove == 480)
        #expect(centerYDuringMove == 240)

        coordinator.unlockFrame()
        let previewAfterUnlock = terminal.isPreviewingResize
        let settledHeight = terminal.bounds.height
        #expect(!previewAfterUnlock)
        #expect(settledHeight == 480)
    }

    @Test("keyboardPushDistance aligns bottom line to target grid rows when cellHeight is provided")
    func pushDistanceAlignsToGridRows() {
        let alignedPush = CoreTerminalView.keyboardPushDistance(
            contentBottomY: 736, fromHeight: 740, toHeight: 412, cellHeight: 16)
        #expect(alignedPush == 336)
    }

    @Test("Keyboard curve 7 is preserved verbatim in container animation options")
    func keyboardCurve7PreservedInOptions() {
        let coordinator = makeCoordinator()
        post(begin: CGRect(x: 0, y: 800, width: 320, height: 300),
             end: CGRect(x: 0, y: 500, width: 320, height: 300))
        let rawOptions = coordinator.hostContainer?.keyboardTransitionOptions.rawValue ?? 0
        #expect(rawOptions == (7 << 16))
    }

    @Test("TerminalKeyboardInsetMonitor keeps keyboardInset nil across normal show/hide notifications")
    func insetMonitorStaysNilOnNormalKeyboardTransitions() {
        let surface = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        window.addSubview(surface)
        var emitted: [Double?] = []
        let monitor = TerminalKeyboardInsetMonitor(surface: surface) { next in
            emitted.append(next)
        }
        let userInfo: [AnyHashable: Any] = [
            UIResponder.keyboardFrameBeginUserInfoKey: NSValue(cgRect: CGRect(x: 0, y: 844, width: 390, height: 300)),
            UIResponder.keyboardFrameEndUserInfoKey: NSValue(cgRect: CGRect(x: 0, y: 544, width: 390, height: 300)),
            UIResponder.keyboardAnimationDurationUserInfoKey: 0.25,
            UIResponder.keyboardAnimationCurveUserInfoKey: 7,
        ]
        withExtendedLifetime(monitor) {
            NotificationCenter.default.post(
                name: UIResponder.keyboardWillChangeFrameNotification, object: nil, userInfo: userInfo)
            NotificationCenter.default.post(
                name: UIResponder.keyboardDidChangeFrameNotification, object: nil, userInfo: userInfo)
            NotificationCenter.default.post(
                name: UIResponder.keyboardWillHideNotification, object: nil, userInfo: userInfo)
            NotificationCenter.default.post(
                name: UIResponder.keyboardDidHideNotification, object: nil, userInfo: userInfo)
        }
        let nonNilCount = emitted.compactMap { $0 }.count
        let emissionCount = emitted.count
        #expect(nonNilCount == 0)
        #expect(emissionCount > 0)
    }

    @Test("Dismissing keyboard keeps live preview until repair bytes arrive instead of flushing an unrepaired frame")
    func dismissApplyDeferredResizeDoesNotFlushUnrepairedFrame() {
        let (coordinator, container, terminal) = makeHostedPane()
        let lines = (1...60).map { "line \($0)" }.joined(separator: "\r\n")
        terminal.feed(Data(lines.utf8))
        let historyReady = terminal.settle { $0.contentBottomY > 400 }
        #expect(historyReady)

        container.frame.size.height = 300
        container.layoutIfNeeded()
        let shrunkRows = terminal.grid.rows

        coordinator.shouldDeferResize = { _, _ in true }
        coordinator.lockFrame(for: 0.25)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 480
        container.layoutIfNeeded()

        let rendersBefore = terminal.renders
        let framesBefore = terminal.framesTaken
        coordinator.applyDeferredResize()

        let rendersAfter = terminal.renders
        let framesAfter = terminal.framesTaken
        let updatedRows = terminal.grid.rows
        let stillPreviewing = terminal.isPreviewingResize
        #expect(rendersAfter == rendersBefore)
        #expect(framesAfter == framesBefore)
        #expect(updatedRows > shrunkRows)
        #expect(!stillPreviewing)
    }

    @Test("Late applyDeferredResize after unlock bridges with a snapshot until the authoritative frame renders")
    func lateDeferredResizeAfterUnlockBridgesWithSnapshotUntilAuthoritativeFrame() {
        let (coordinator, container, terminal) = makeHostedPane()
        let rowCount = terminal.rows.gridRows
        let cursorText = String(repeating: "\r\n", count: max(0, rowCount - 1)) + "prompt> "
        terminal.feed(Data(cursorText.utf8))
        let ready = terminal.settle { $0.contentBottomY > 300 }
        #expect(ready)

        coordinator.shouldDeferResize = { _, _ in true }
        coordinator.lockFrame(for: 0.25)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 300
        container.layoutIfNeeded()
        coordinator.unlockFrame()

        let redrawsBefore = terminal.fullRedraws
        coordinator.applyDeferredResize()
        let pendingAfterApply = container.resizePending
        let extraDuring = container.subviews.filter { $0 !== terminal }
        let redrawsDuring = terminal.fullRedraws
        let targetRows = terminal.grid.rows
        #expect(!pendingAfterApply)
        #expect(extraDuring.count == 1)
        #expect(redrawsDuring == redrawsBefore)

        terminal.feed(Data("\u{1b}[2J\u{1b}[1;1Hsettled".utf8))
        let renderedAuthoritative = terminal.settle {
            $0.rows.gridRows == targetRows && container.subviews.count == 1
        }
        let extraAfter = container.subviews.filter { $0 !== terminal }
        #expect(renderedAuthoritative)
        #expect(extraAfter.isEmpty)
    }

    @Test("Rapid expand then immediate dismiss before capture re-defers back to the original size")
    func rapidExpandThenDismissBeforeCaptureReDefersBackToAuthoritativeSize() {
        let (coordinator, container, terminal) = makeHostedPane()
        let rowCount = terminal.rows.gridRows
        let cursorText = String(repeating: "\r\n", count: max(0, rowCount - 1)) + "prompt> "
        terminal.feed(Data(cursorText.utf8))
        let ready = terminal.settle { $0.contentBottomY > 300 }
        #expect(ready)

        var deferredSizes: [(Int, Int)] = []
        coordinator.shouldDeferResize = { cols, rows in
            deferredSizes.append((cols, rows))
            return true
        }

        // Expand keyboard (480 -> 300): defers shrunk size while frameLocked.
        coordinator.lockFrame(for: 0.25)
        coordinator.coverForKeyboard(duration: 0.25, options: [])
        container.frame.size.height = 300
        container.layoutIfNeeded()
        let afterExpandCount = deferredSizes.count
        #expect(afterExpandCount == 1)

        // Immediately dismiss keyboard (300 -> 480) before the 300-row capture lands.
        container.frame.size.height = 480
        container.layoutIfNeeded()
        let afterReverseCount = deferredSizes.count
        let reversedRows = deferredSizes.last?.1 ?? 0
        #expect(afterReverseCount == 2)
        #expect(reversedRows == rowCount)

        // Unlocking must keep the reversed resize gated until applyDeferredResize() runs.
        coordinator.unlockFrame()
        let pendingAfterUnlock = container.resizePending
        #expect(pendingAfterUnlock)

        coordinator.applyDeferredResize()
        let pendingAfterApply = container.resizePending
        let finalRows = terminal.grid.rows
        #expect(!pendingAfterApply)
        #expect(finalRows == rowCount)
    }

    @Test("Foreground reconcile restores stale keyboard push offset even when bounds match authoritativeSize")
    func foregroundReconcileRestoresMisalignedFrameWhenBoundsMatchAuthoritativeSize() {
        let (coordinator, container, terminal) = makeHostedPane()
        let expectedFrame = container.bounds
        let baselineSize = terminal.frame.size
        #expect(baselineSize == expectedFrame.size)

        // Simulate a stale keyboard push-up offset left behind across background/foreground.
        terminal.frame.origin.y = -240
        let driftedFrame = terminal.frame
        #expect(driftedFrame.origin.y == -240)

        coordinator.reconcileOnForeground()
        let restoredFrame = terminal.frame
        #expect(restoredFrame == expectedFrame)
    }

    @Test("Foreground reconcile clears stale keyboard inset when no keyboard host is visible")
    func foregroundReconcileClearsStaleKeyboardInsetWhenNoKeyboardHostIsVisible() {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        let host = UIViewController()
        window.rootViewController = host
        let surface = UIView(frame: window.bounds)
        host.view.addSubview(surface)
        window.isHidden = false
        surface.layoutIfNeeded()
        defer { window.isHidden = true }

        var recorded: [Double?] = []
        let monitor = TerminalKeyboardInsetMonitor(
            surface: surface,
            hostProvider: { nil },
            onInsetChange: { recorded.append($0) }
        )

        let screenHeight = window.windowScene?.screen.bounds.height ?? window.bounds.height
        let screenWidth = window.windowScene?.screen.bounds.width ?? window.bounds.width
        let offScreen = CGRect(x: 0, y: screenHeight, width: screenWidth, height: 320)
        let onScreen = CGRect(x: 0, y: screenHeight - 320, width: screenWidth, height: 320)
        NotificationCenter.default.post(
            name: UIResponder.keyboardWillChangeFrameNotification,
            object: nil,
            userInfo: [
                UIResponder.keyboardFrameBeginUserInfoKey: NSValue(cgRect: offScreen),
                UIResponder.keyboardFrameEndUserInfoKey: NSValue(cgRect: onScreen),
            ]
        )

        monitor.noteAppBecameActive()
        let latest = recorded.last ?? nil
        let hasRecorded = !recorded.isEmpty
        #expect(hasRecorded)
        #expect(latest == 0)
    }

    @Test("Foreground reconcile uses keyboardLayoutGuide when host view is unavailable")
    func foregroundReconcileUsesKeyboardLayoutGuideWhenHostViewIsUnavailable() {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        let host = UIViewController()
        window.rootViewController = host
        let surface = UIView(frame: window.bounds)
        host.view.addSubview(surface)
        window.isHidden = false
        surface.layoutIfNeeded()
        defer { window.isHidden = true }

        var recorded: [Double?] = []
        let monitor = TerminalKeyboardInsetMonitor(
            surface: surface,
            hostProvider: { nil },
            guideOverlapProvider: { 336 },
            onInsetChange: { recorded.append($0) }
        )

        monitor.noteAppBecameActive()
        let latest = recorded.last ?? nil
        let hasRecorded = !recorded.isEmpty
        #expect(hasRecorded)
        #expect(latest == 336)
    }

    @Test("Foreground reconcile does not force zero when live probes are indeterminate")
    func foregroundReconcileDoesNotForceZeroWhenLiveProbesAreIndeterminate() {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        let host = UIViewController()
        window.rootViewController = host
        let surface = UIView(frame: window.bounds)
        host.view.addSubview(surface)
        window.isHidden = false
        surface.layoutIfNeeded()
        defer { window.isHidden = true }

        var recorded: [Double?] = []
        let monitor = TerminalKeyboardInsetMonitor(
            surface: surface,
            hostProvider: { nil },
            guideOverlapProvider: { nil },
            onInsetChange: { recorded.append($0) }
        )

        let screenHeight = window.windowScene?.screen.bounds.height ?? window.bounds.height
        let screenWidth = window.windowScene?.screen.bounds.width ?? window.bounds.width
        let offScreen = CGRect(x: 0, y: screenHeight, width: screenWidth, height: 320)
        let onScreen = CGRect(x: 0, y: screenHeight - 320, width: screenWidth, height: 320)
        NotificationCenter.default.post(
            name: UIResponder.keyboardWillChangeFrameNotification,
            object: nil,
            userInfo: [
                UIResponder.keyboardFrameBeginUserInfoKey: NSValue(cgRect: offScreen),
                UIResponder.keyboardFrameEndUserInfoKey: NSValue(cgRect: onScreen),
            ]
        )

        monitor.noteAppBecameActive()
        let latest = recorded.last ?? nil
        #expect(latest != 0)
    }

    @Test("keyboardDidChangeFrame recovers from stale zero inset")
    func keyboardDidChangeFrameRecoversFromStaleZeroInset() {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        let host = UIViewController()
        window.rootViewController = host
        let surface = UIView(frame: window.bounds)
        host.view.addSubview(surface)
        window.isHidden = false
        surface.layoutIfNeeded()
        defer { window.isHidden = true }

        var recorded: [Double?] = []
        let monitor = TerminalKeyboardInsetMonitor(
            surface: surface,
            hostProvider: { nil },
            guideOverlapProvider: { 0 },
            onInsetChange: { recorded.append($0) }
        )

        monitor.noteAppBecameActive()
        let afterActive = recorded.last ?? nil
        #expect(afterActive == 0)

        let screenHeight = window.windowScene?.screen.bounds.height ?? window.bounds.height
        let screenWidth = window.windowScene?.screen.bounds.width ?? window.bounds.width
        let offScreen = CGRect(x: 0, y: screenHeight, width: screenWidth, height: 320)
        let onScreen = CGRect(x: 0, y: screenHeight - 320, width: screenWidth, height: 320)
        withExtendedLifetime(monitor) {
            NotificationCenter.default.post(
                name: UIResponder.keyboardDidChangeFrameNotification,
                object: nil,
                userInfo: [
                    UIResponder.keyboardFrameBeginUserInfoKey: NSValue(cgRect: offScreen),
                    UIResponder.keyboardFrameEndUserInfoKey: NSValue(cgRect: onScreen),
                ]
            )
        }

        let recovered = recorded.last ?? nil
        #expect(recovered == 320)
    }

    @Test("Guide layout self-heals stale zero inset without hijacking normal nil transitions")
    func guideLayoutSelfHealsStaleZeroInsetWithoutHijackingNormalNilTransitions() {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        let host = UIViewController()
        window.rootViewController = host
        let surface = UIView(frame: window.bounds)
        host.view.addSubview(surface)
        window.isHidden = false
        surface.layoutIfNeeded()
        defer { window.isHidden = true }

        var guideHeight: CGFloat = 0
        var recorded: [Double?] = []
        let monitor = TerminalKeyboardInsetMonitor(
            surface: surface,
            hostProvider: { nil },
            guideOverlapProvider: { guideHeight },
            onInsetChange: { recorded.append($0) }
        )

        guideHeight = 336
        monitor.reconcileGuideLayout()
        let stayedEmptyWhenNil = recorded.isEmpty
        #expect(stayedEmptyWhenNil)

        guideHeight = 0
        monitor.noteAppBecameActive()
        let afterActive = recorded.last ?? nil
        #expect(afterActive == 0)

        guideHeight = 336
        monitor.reconcileGuideLayout()
        let healed = recorded.last ?? nil
        #expect(healed == 336)
    }
}
