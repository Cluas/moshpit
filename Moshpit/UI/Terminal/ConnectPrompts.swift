import SwiftUI

/// What a connect asks the person on its way in, presented by the app over
/// whatever is frontmost (``PromptOverlay``, B632):
///
/// - the server's host key, before it is trusted: the NSH sheet
///   (``HostKeyNSHPage``, `ui/src/host_key.rs`), whose fingerprints are
///   mono and selectable; a swipe down declines, as its Cancel does;
/// - the passphrase of a key stored behind one, and what the server asks
///   at sign-in beyond the password (B563): the system's alert with a
///   field, as NSH's alerts are the system's but have no field. A secret is
///   typed only into the host's own field (NSH-GAPS #11). Return answers
///   (the field's submit: no preferred action, whose iOS 26 blue the
///   accent can't reach), as the card's field did.
///
/// They replace the SwiftUI cards (`hostKeyPromptCard`,
/// `KeyPassphrasePromptCard`, `SignInQuestionCard`), word for word.
extension View {
    func connectPrompts(
        hostKey: @escaping () -> TerminalViewModel.HostKeyPrompt?,
        passphrase: @escaping () -> TerminalViewModel.KeyPassphrasePrompt?,
        question: @escaping () -> TerminalViewModel.SignInQuestion?
    ) -> some View {
        modifier(ConnectPrompts(hostKey: hostKey, passphrase: passphrase, question: question))
    }
}

private struct ConnectPrompts: ViewModifier {
    let hostKey: () -> TerminalViewModel.HostKeyPrompt?
    let passphrase: () -> TerminalViewModel.KeyPassphrasePrompt?
    let question: () -> TerminalViewModel.SignInQuestion?
    @State private var passphraseController: SignalInputSheetController?
    @State private var questionController: SignalInputSheetController?

    private func presentPassphraseIfNeeded(_ prompt: TerminalViewModel.KeyPassphrasePrompt?) {
        passphraseController?.dismissProgrammatically()
        passphraseController = nil
        guard let prompt else { return }
        passphraseController = NSHTextPrompt.presentInput(
            title: String(localized: "Key Passphrase"),
            message: prompt.message,
            symbol: "key.fill",
            placeholder: String(localized: "Passphrase"),
            confirmTitle: String(localized: "Unlock"),
            isSecure: true,
            fieldAccessibilityIdentifier: "passphrase-field",
            in: PromptWindowController.shared.currentWindow,
            onConfirm: { typed in
                passphraseController = nil
                prompt.decide(typed)
            },
            onCancel: {
                passphraseController = nil
                prompt.decide(nil)
            })
    }

    private func presentQuestionIfNeeded(_ prompt: TerminalViewModel.SignInQuestion?) {
        questionController?.dismissProgrammatically()
        questionController = nil
        guard let prompt else { return }
        questionController = NSHTextPrompt.presentInput(
            title: prompt.title,
            message: prompt.words,
            symbol: "lock.shield.fill",
            placeholder: String(localized: "Answer"),
            confirmTitle: String(localized: "Send"),
            isSecure: !prompt.echo,
            contentType: .oneTimeCode,
            fieldAccessibilityIdentifier: "sign-in-answer",
            in: PromptWindowController.shared.currentWindow,
            onConfirm: { typed in
                questionController = nil
                prompt.decide(typed)
            },
            onCancel: {
                questionController = nil
                prompt.decide(nil)
            })
    }

    func body(content: Content) -> some View {
        let key = passphrase()
        let asked = question()
        content
            .appSheet(item: HostKeyNSHPage.binding(hostKey)) { prompt in
                HostKeyNSHPage(prompt: prompt)
            }
            .onChange(of: key?.id, initial: true) { _, _ in
                presentPassphraseIfNeeded(passphrase())
            }
            .onChange(of: asked?.id, initial: true) { _, _ in
                presentQuestionIfNeeded(question())
            }
    }
}

extension TerminalViewModel.KeyPassphrasePrompt {
    /// What its alert says: the card's words.
    var message: String {
        wrong
            ? String(localized: "That passphrase doesn't unlock this key.")
            : String(localized: "The key for \(host) is locked with a passphrase. Enter it once: from then on the Keychain on this device protects the key, as it does every key you import.")
    }
}

extension TerminalViewModel.SignInQuestion {
    /// Its alert's title: the card's.
    var title: String { String(localized: "Sign In to \(host)") }
}

/// The host-key sheet (`ui/src/host_key.rs`): the prompt posted once as
/// `{"op": "hostKey", …}`, the page's `trust` and `decline` answered
/// through `prompt.decide`. If its screen can't run, the sheet says so and
/// a swipe or its Cancel declines.
struct HostKeyNSHPage: View {
    let prompt: TerminalViewModel.HostKeyPrompt
    @State private var failed = false
    /// Answered once: a second press while the sheet leaves is nothing.
    @State private var answered = false

    var body: some View {
        if failed {
            NSHSheetFailed { failed = false }
        } else {
            NSHPage(
                screen: .hostKey,
                attach: { $0.post(json: Self.message(prompt)) },
                onMessage: { message in
                    guard !answered, let trust = Self.decision(message) else { return }
                    answered = true
                    prompt.decide(trust)
                },
                onFailure: { failed = true })
                // One page per prompt: a reused view can never show one
                // prompt's fingerprint while answering another's.
                .id(prompt.id)
                .ignoresSafeArea(.all)
                .background(Ink.pageBG)
                .presentationDetents(
                    prompt.previousFingerprint != nil || prompt.conflicting
                        ? [.large]
                        : [.medium, .large]
                )
                .presentationDragIndicator(.visible)
        }
    }

    /// The screen's `{"op": "hostKey", …}` for `prompt`.
    nonisolated static func message(_ prompt: TerminalViewModel.HostKeyPrompt) -> String {
        var fields: [String: Any] = [
            "op": "hostKey", "host": prompt.host, "port": prompt.port, "fingerprint": prompt.fingerprint,
        ]
        if let previous = prompt.previousFingerprint { fields["previous"] = previous }
        if let older = prompt.olderAlgorithm { fields["olderAlgorithm"] = older }
        if prompt.conflicting { fields["conflicting"] = true }
        if prompt.connectedBefore { fields["connectedBefore"] = true }
        let data = (try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }

    /// Whether the page's `message` trusts the key (true), declines it
    /// (false), or is neither (nil: its `failed` and `retry`, which the
    /// surface handles).
    nonisolated static func decision(_ message: [String: Any]) -> Bool? {
        switch message["ev"] as? String {
        case "trust": true
        case "decline": false
        default: nil
        }
    }

    /// The sheet's item: the prompt `current` reads. A swipe down declines
    /// the prompt the sheet shows, and only while it is still the one
    /// asked: a prompt already answered (its `decide` clears it) is not
    /// answered again.
    static func binding(_ current: @escaping () -> TerminalViewModel.HostKeyPrompt?)
        -> Binding<TerminalViewModel.HostKeyPrompt?> {
        let shown = current()?.id
        return Binding(get: current, set: { new in
            guard new == nil, let asked = current(), asked.id == shown else { return }
            asked.decide(false)
        })
    }
}
