import UIKit

// The sideways drag that switches panes, when the host moves the terminal
// with it (the NSH stage, ``TerminalSwipe``): reported from the first move
// past the axis lock to the lift, instead of one switch on the lift. A drag
// that starts at the leading edge toward the trailing side is the system's
// back gesture, and is left to it. VoiceOver can't swipe through its own
// gestures: every row offers Next pane, Previous pane and Show all panes
// instead.

extension CoreTerminalView {
    /// The strip along the leading edge yielded to UIKit's interactive pop
    /// gesture when a back stack is actually present.
    static let backEdge: CGFloat = 20

    /// Wires `require(toFail:)` against the enclosing navigation controller's
    /// interactive pop gesture recognizer so edge-back swipes resolve cleanly
    /// without a dead zone when there is no back stack.
    func coordinateInteractivePop() {
        guard let pan = gestures.pan, let pop = interactivePopGesture else { return }
        pan.require(toFail: pop)
    }

    /// The enclosing navigation controller's interactive pop gesture when a
    /// back stack exists (more than one view controller).
    private var interactivePopGesture: UIGestureRecognizer? {
        var responder: UIResponder? = next
        while let current = responder {
            if let nav = current as? UINavigationController {
                guard nav.viewControllers.count > 1,
                      let pop = nav.interactivePopGestureRecognizer,
                      pop.isEnabled else { return nil }
                return pop
            }
            responder = current.next
        }
        return nil
    }

    /// One move of a sideways drag (`handlePan`'s `.changed` once the axis
    /// locked sideways).
    func trackSwipe(_ g: UIPanGestureRecognizer) {
        guard let delegate = surfaceDelegate, delegate.surfaceTracksSwipe, !gestures.swipeRefused else { return }
        let t = g.translation(in: self)
        if !gestures.swiping {
            if interactivePopGesture != nil {
                let ltr = effectiveUserInterfaceLayoutDirection == .leftToRight
                let start = g.location(in: self).x - t.x
                let fromEdge = ltr ? start < Self.backEdge : start > bounds.width - Self.backEdge
                let towardTrailing = ltr ? t.x > 0 : t.x < 0
                if fromEdge, towardTrailing {
                    gestures.swipeRefused = true
                    return
                }
            }
            gestures.swiping = true
            delegate.surface(self, swipe: .began)
        }
        delegate.surface(self, swipe: .moved(t.x))
    }

    /// The end of a sideways drag: true when the host had it (moved it, or
    /// left it to the back gesture), so no switch on the lift.
    func endSwipe(_ g: UIPanGestureRecognizer, cancelled: Bool = false) -> Bool {
        defer {
            gestures.swiping = false
            gestures.swipeRefused = false
        }
        if gestures.swipeRefused { return true }
        guard gestures.swiping else { return surfaceDelegate?.surfaceTracksSwipe == true }
        let swipe: TerminalSwipe = cancelled
            ? .cancelled
            : .ended(g.translation(in: self).x, velocity: g.velocity(in: self).x)
        surfaceDelegate?.surface(self, swipe: swipe)
        return true
    }

    /// Next pane, Previous pane and Show all panes, on every row VoiceOver
    /// reads (none where nothing switches).
    func paneSwitchActions() -> [UIAccessibilityCustomAction] {
        guard let delegate = surfaceDelegate else { return [] }
        var actions: [UIAccessibilityCustomAction] = []
        if delegate.surfaceCanSwitch {
            actions += [(String(localized: "Next pane"), true), (String(localized: "Previous pane"), false)]
                .map { name, forward in
                    UIAccessibilityCustomAction(name: name) { [weak self] _ in
                        guard let self, let delegate = self.surfaceDelegate, delegate.surfaceCanSwitch else { return false }
                        delegate.surface(self, switchForward: forward)
                        return true
                    }
                }
        }
        if delegate.surfaceCanShowAll {
            actions.append(UIAccessibilityCustomAction(name: String(localized: "Show all panes")) { [weak self] _ in
                guard let self, let delegate = self.surfaceDelegate, delegate.surfaceCanShowAll else { return false }
                delegate.surfaceShowAll(self)
                return true
            })
        }
        return actions
    }
}
