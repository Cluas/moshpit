import XCTest

/// Adding a host and taking it away again, on the NSH pages: Home's +, the
/// connection form (name, host, user, a password, which Save needs), the
/// saved row on Home, then its long-press menu's Delete… and the
/// confirmation. Replaces MainFlowUITest's SwiftUI walk of the form. Runs
/// on CI's simulator: the host is example.com's and never dialed (a saved
/// row connects only when tapped).
final class NSHConnectionFlowUITest: XCTestCase {

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    /// Save waits for what a connection needs; Use Mosh shows its rows (the
    /// prediction, the mosh-server path) only while it is on: rows for a
    /// Mosh that is off would say something untrue.
    @MainActor
    func testSaveWaitsForAHostAndMoshShowsItsRowsOnlyWhenOn() throws {
        let app = NSHFlow.launch()
        app.tapNSH("home-add")
        app.waitNSH("connection-form")
        let save = app.waitNSH("save-and-connect")
        XCTAssertFalse(save.isEnabled, "Save & Connect is enabled on an empty form")

        // A new connection starts with Mosh as Settings' default says
        // (run 11: on), so the flow reads the switch first and checks both
        // ways from there.
        let mosh = app.waitNSH("toggle-use-mosh")
        if !mosh.isHittable { app.reveal(mosh) }
        let rows = app.nsh("connection-form-predict")
        let startsOn = try XCTUnwrap(mosh.isOn, "Use Mosh reports no state: \(mosh.spoken)")
        XCTAssertEqual(rows.exists, startsOn, "Mosh's rows don't follow Use Mosh (on: \(startsOn))")
        mosh.tap()
        if startsOn {
            XCTAssertTrue(rows.waitForNonExistence(timeout: 5), "Mosh's rows stayed after turning it off")
        } else {
            XCTAssertTrue(rows.waitForExistence(timeout: 5), "turning Use Mosh on showed none of its rows")
        }
        app.nsh("toggle-use-mosh").tap()
        XCTAssertEqual(app.nsh("toggle-use-mosh").isOn, startsOn, "Use Mosh didn't flip back")

        app.tapNSH("connection-form-cancel")
        app.waitNSH("home-settings", "Cancel didn't go back to Home")
    }

    @MainActor
    func testAddAHostThenDeleteIt() throws {
        let app = NSHFlow.launch()
        let name = "flow-box"

        app.tapNSH("home-add")
        app.waitNSH("connection-form")
        app.typeNSH("connection-form-name", name)
        app.typeNSH("connection-form-host", "devbox.example.com")
        app.typeNSH("connection-form-username", "dev")
        let password = app.nsh("connection-form-password")
        if !password.waitForExistence(timeout: 3) {
            // A form that opened on Key: Password is the auth control's
            // first segment.
            app.waitNSH("connection-form-auth").buttons.element(boundBy: 0).tap()
        }
        app.tapNSH("connection-form-password")
        app.nsh("connection-form-password").typeText("not-a-real-password")

        let save = app.waitNSH("save-and-connect")
        XCTAssertTrue(save.isEnabled, "Save & Connect stays disabled with a host, a user and a password")
        save.tap()
        let alert = app.alerts.firstMatch
        let back = app.nsh("terminal-back")
        let homeRow = app.nsh("connection-card-\(name)")
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")

        // Phase 1: wait for Save & Connect to dismiss the form and push TerminalScreen
        // (or raise a fast-fail connection alert) so we don't exit early on Home.
        let enteredTerminalDeadline = Date().addingTimeInterval(NSHFlow.timeout)
        while !back.exists && !alert.exists && !app.buttons["Back to Home"].exists
                && Date() < enteredTerminalDeadline {
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }

        // Phase 2: return cleanly to Home and ensure both terminal and alert are gone.
        var lastBackAttempt: Date?
        var unhittableSince: Date?
        var fallbackAttempts = 0
        let returnDeadline = Date().addingTimeInterval(25)
        while (!homeRow.exists || back.exists || alert.exists) && Date() < returnDeadline {
            let directBackToHome = app.buttons["Back to Home"]
            if directBackToHome.exists && directBackToHome.isHittable {
                directBackToHome.tap()
                lastBackAttempt = Date()
                unhittableSince = nil
                RunLoop.current.run(until: Date().addingTimeInterval(0.3))
                continue
            }
            let directStayHere = app.buttons["Stay here"]
            if directStayHere.exists && directStayHere.isHittable {
                directStayHere.tap()
                RunLoop.current.run(until: Date().addingTimeInterval(0.2))
                continue
            }
            if alert.exists {
                let backToHome = alert.buttons["Back to Home"]
                if backToHome.exists && backToHome.isHittable {
                    backToHome.tap()
                    lastBackAttempt = Date()
                    unhittableSince = nil
                    RunLoop.current.run(until: Date().addingTimeInterval(0.3))
                    continue
                }
                let stayHere = alert.buttons["Stay here"]
                if stayHere.exists && stayHere.isHittable {
                    stayHere.tap()
                    RunLoop.current.run(until: Date().addingTimeInterval(0.2))
                    continue
                }
            }
            let springboardAlert = springboard.alerts.firstMatch
            if springboardAlert.exists {
                var dismissed = false
                for title in ["Not Now", "Don’t Allow", "Don't Allow", "Cancel", "OK"] {
                    let button = springboardAlert.buttons[title]
                    if button.exists && button.isHittable {
                        button.tap()
                        dismissed = true
                        break
                    }
                }
                if !dismissed {
                    let buttons = springboardAlert.buttons
                    for i in 0..<buttons.count {
                        let button = buttons.element(boundBy: i)
                        if button.exists && button.isHittable {
                            button.tap()
                            dismissed = true
                            break
                        }
                    }
                }
                if dismissed {
                    RunLoop.current.run(until: Date().addingTimeInterval(0.3))
                    continue
                }
            }
            if back.exists && back.isHittable {
                unhittableSince = nil
                let canTap = lastBackAttempt.map { Date().timeIntervalSince($0) > 2.5 } ?? true
                if canTap {
                    back.tap()
                    lastBackAttempt = Date()
                    RunLoop.current.run(until: Date().addingTimeInterval(0.5))
                    continue
                }
            } else if back.exists {
                if unhittableSince == nil {
                    unhittableSince = Date()
                }
                if let since = unhittableSince,
                   Date().timeIntervalSince(since) >= 2.5,
                   fallbackAttempts < 3 {
                    if fallbackAttempts < 2 {
                        back.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
                    } else {
                        app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5))
                            .press(forDuration: 0.05,
                                   thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.5)))
                    }
                    fallbackAttempts += 1
                    lastBackAttempt = Date()
                    unhittableSince = Date()
                    RunLoop.current.run(until: Date().addingTimeInterval(1.0))
                    continue
                }
            } else {
                unhittableSince = nil
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }

        // Home lists it, saved and not connected.
        let homeSettings = app.nsh("home-settings")
        if !homeRow.waitForExistence(timeout: 20) {
            let diag = [
                "back=(\(back.exists), hittable=\(back.isHittable), frame=\(back.frame))",
                "homeSettings=\(homeSettings.exists)",
                "alerts=\(app.alerts.count)",
                "sheets=\(app.sheets.count)",
                "backToHomeBtn=\(app.buttons["Back to Home"].exists)",
                "springboardAlerts=\(springboard.alerts.count)",
            ].joined(separator: ", ")
            XCTFail("the saved host never showed on Home (\(diag))")
        }
        let row = homeRow
        XCTAssertTrue(row.spoken.contains("devbox.example.com") || row.spoken.contains(name),
                      "the saved row says neither its name nor its host: \(row.spoken)")

        // Its menu deletes it, once confirmed. The row's swipe tray has a
        // Delete… too, out of sight: the menu's is the one on screen.
        let delete = app.buttons.matching(NSPredicate(format: "label == 'Delete…'"))
        pressForMenu(row, until: delete.firstMatch, "the saved row's menu never opened")
        let shown = (0..<delete.count).map { delete.element(boundBy: $0) }.first { $0.isHittable }
        try XCTUnwrap(shown, "no Delete… on screen").tap()
        let confirm = app.buttons.matching(NSPredicate(format: "label == 'Delete'")).firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "deleting asked nothing")
        confirm.tap()
        XCTAssertTrue(row.waitForNonExistence(timeout: NSHFlow.timeout), "the host is still on Home after Delete")
    }
}
