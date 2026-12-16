import Foundation
import Testing
import UIKit
@testable import Moshpit

/// Floating Signal Room confirmation sheet tests and row menu anchoring checks.
@Suite("NSH confirmations render Signal Room floating sheets")
@MainActor
struct NSHConfirmationTests {
    private func page() -> (UIWindow, UIView, UIView) {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let surface = UIView(frame: window.bounds)
        let row = UIView(frame: CGRect(x: 16, y: 620, width: 358, height: 56))
        row.accessibilityIdentifier = "home-pane-C-w1:p2"
        surface.addSubview(row)
        window.addSubview(surface)
        window.isHidden = false
        return (window, surface, row)
    }

    @Test("the menu remembers the row it opened on")
    func menuRemembersItsRow() {
        let (window, surface, row) = page()
        defer { window.isHidden = true }
        let menus = NSHContextMenus()
        menus.menus = [row.accessibilityIdentifier!: { [] }]
        menus.install(on: surface)
        #expect(menus.openedView == nil, "no menu opened yet")
        let config = menus.contextMenuInteraction(UIContextMenuInteraction(delegate: menus),
                                                  configurationForMenuAtLocation: CGPoint(x: 100, y: 640))
        #expect(config != nil)
        #expect(menus.openedView === row)
        #expect(menus.surfaceView === surface)
        row.removeFromSuperview()
        #expect(menus.openedView == nil, "a row no longer on screen is no anchor")
    }

    @Test("B499: a swipe tray's action updates menus.openedView to its row")
    func trayActionNamesItsRow() {
        let (window, surface, row) = page()
        defer { window.isHidden = true }
        let other = UIView(frame: CGRect(x: 16, y: 700, width: 358, height: 56))
        other.accessibilityIdentifier = "home-window-C-w1:t1"
        surface.addSubview(other)
        let menus = NSHContextMenus()
        menus.install(on: surface)
        menus.anchor(to: ["ev": "kill-pane", "connection": "C", "pane": "w1:p2", "row": "home-pane-C-w1:p2"])
        #expect(menus.openedView === row)
        menus.anchor(to: ["ev": "kill-window", "connection": "C", "window": "w1:t1", "row": "home-window-C-w1:t1"])
        #expect(menus.openedView === other)
        menus.anchor(to: ["ev": "kill-pane", "connection": "C", "pane": "w1:p2"])
        #expect(menus.openedView === other)
        menus.anchor(to: ["ev": "kill-pane", "row": "home-pane-C-gone"])
        #expect(menus.openedView === other)
    }

    @Test("floating sheet builds overFullScreen card with context, destructive action, and Cancel")
    func sheetShapeAndCallbacks() {
        var killed = 0
        var cancelled = 0
        let controller = NSHConfirmation.makeController(
            title: "Kill “xyx”?",
            message: "What runs in this pane stops immediately.",
            context: "claude · ~/code/xyx",
            symbol: "xmark.circle.fill",
            actions: [.init(title: "Kill Pane", symbol: "xmark.circle.fill", destructive: true) {
                killed += 1
            }],
            cancelTitle: "Cancel",
            cancel: { cancelled += 1 })
        _ = controller.view

        let titleText = controller.titleLabel.text
        let contextText = controller.contextLabel?.text
        let messageText = controller.messageLabel?.text
        let actionLabels = controller.actionButtons.map { $0.accessibilityLabel }
        let cancelLabel = controller.cancelButton.accessibilityLabel

        #expect(controller.modalPresentationStyle == .overFullScreen)
        #expect(titleText == "Kill “xyx”?")
        #expect(contextText == "claude · ~/code/xyx")
        #expect(messageText == "What runs in this pane stops immediately.")
        #expect(actionLabels == ["Kill Pane"])
        #expect(cancelLabel == "Cancel")
        #expect(controller.isDestructiveHeader == true)

        controller.triggerAction(at: 0)
        // Double trigger is ignored once completed.
        controller.triggerCancel()
        #expect(killed == 1)
        #expect(cancelled == 0)
    }

    @Test("cancelling floating sheet runs cancel handler once")
    func cancelRunsOnce() {
        var killed = 0
        var cancelled = 0
        let controller = NSHConfirmation.makeController(
            title: "Switch host",
            symbol: "arrow.left.arrow.right",
            isDestructiveHeader: false,
            actions: [
                .init(title: "work", subtitle: "dev@192.0.2.1", badge: "Needs you", badgeIsAttention: true) {
                    killed += 1
                },
                .init(title: "All hosts", symbol: "house") {},
            ],
            cancelTitle: "Cancel",
            cancel: { cancelled += 1 })
        _ = controller.view

        let actionLabels = controller.actionButtons.map { $0.accessibilityLabel }
        #expect(controller.isDestructiveHeader == false)
        #expect(actionLabels == ["work", "All hosts"])

        controller.triggerCancel()
        controller.triggerAction(at: 0)
        #expect(killed == 0)
        #expect(cancelled == 1)
    }
}
