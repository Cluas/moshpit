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
}
