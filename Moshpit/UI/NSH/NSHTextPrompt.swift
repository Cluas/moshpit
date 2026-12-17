import MoshpitKit
import UIKit

/// Presents unified Signal Room floating input sheets (docked above the keyboard
/// with high-contrast action buttons) for NSH prompts (`ui/src/terminal/prompt.rs`),
/// Home row modals, and connection credential prompts.
@MainActor
enum NSHTextPrompt {
    /// The screen's answer to prompt `id`.
    nonisolated static func answer(id: UInt32, text: String?) -> PageMessage {
        .prompted(id: id, text: text)
    }

    /// Builds a `SignalInputSheetController` for presentation or unit-test inspection.
    static func makeController(title: String,
                               message: String? = nil,
                               symbol: String? = nil,
                               placeholder: String = "",
                               initialText: String = "",
                               confirmTitle: String,
                               cancelTitle: String = String(localized: "Cancel"),
                               isSecure: Bool = false,
                               contentType: UITextContentType? = nil,
                               fieldAccessibilityIdentifier: String = "nsh-prompt-field",
                               validate: ((String) -> String?)? = nil,
                               onConfirm: @escaping (String) -> Void,
                               onCancel: @escaping () -> Void) -> SignalInputSheetController {
        SignalInputSheetController(
            title: title,
            message: message,
            symbol: symbol,
            placeholder: placeholder,
            initialText: initialText,
            confirmTitle: confirmTitle,
            cancelTitle: cancelTitle,
            isSecure: isSecure,
            contentType: contentType,
            fieldAccessibilityIdentifier: fieldAccessibilityIdentifier,
            validate: validate,
            onConfirm: onConfirm,
            onCancel: onCancel)
    }

    /// Presents a Signal Room input sheet over `targetWindow` (or `source`'s /
    /// the active key window) once any dismissing context menu settles.
    @discardableResult
    static func presentInput(title: String,
                             message: String? = nil,
                             symbol: String? = nil,
                             placeholder: String = "",
                             initialText: String = "",
                             confirmTitle: String,
                             cancelTitle: String = String(localized: "Cancel"),
                             isSecure: Bool = false,
                             contentType: UITextContentType? = nil,
                             fieldAccessibilityIdentifier: String = "nsh-prompt-field",
                             interfaceStyle: UIUserInterfaceStyle = .unspecified,
                             in targetWindow: UIWindow? = nil,
                             from source: UIView? = nil,
                             validate: ((String) -> String?)? = nil,
                             onConfirm: @escaping (String) -> Void,
                             onCancel: @escaping () -> Void) -> SignalInputSheetController? {
        guard let window = targetWindow ?? source?.window ?? NSHConfirmation.activeKeyWindow() else {
            return nil
        }
        let controller = makeController(
            title: title,
            message: message,
            symbol: symbol,
            placeholder: placeholder,
            initialText: initialText,
            confirmTitle: confirmTitle,
            cancelTitle: cancelTitle,
            isSecure: isSecure,
            contentType: contentType,
            fieldAccessibilityIdentifier: fieldAccessibilityIdentifier,
            validate: validate,
            onConfirm: onConfirm,
            onCancel: onCancel)
        if interfaceStyle != .unspecified {
            controller.overrideUserInterfaceStyle = interfaceStyle
        }
        Task { @MainActor in
            for _ in 0..<20 {
                let top = NSHConfirmation.topmost(in: window)
                if !(top?.isBeingDismissed ?? false), !(top?.isBeingPresented ?? false) { break }
                try? await Task.sleep(for: .milliseconds(50))
            }
            guard !controller.isCompleted, let top = NSHConfirmation.topmost(in: window) else {
                if !controller.isCompleted { onCancel() }
                return
            }
            top.present(controller, animated: false)
        }
        return controller
    }

    /// Asks `question` over the screen `view` is on; `answer` hears the
    /// screen's message (once).
    static func present(_ question: TextPromptQuestion, from view: UIView,
                        answer: @escaping (PageMessage) -> Void) {
        var answered = false
        let finish = { (text: String?) in
            guard !answered else { return }
            answered = true
            answer(Self.answer(id: question.id, text: text))
        }
        let symbol = question.text.isEmpty ? "plus.circle.fill" : "pencil"
        let presented = presentInput(
            title: question.title,
            message: question.message,
            symbol: symbol,
            placeholder: question.placeholder,
            initialText: question.text,
            confirmTitle: question.confirm,
            cancelTitle: question.cancel,
            fieldAccessibilityIdentifier: "nsh-prompt-field",
            interfaceStyle: view.traitCollection.userInterfaceStyle,
            from: view,
            onConfirm: { finish($0) },
            onCancel: { finish(nil) })
        if presented == nil {
            Log.ui.error("prompt: no screen to ask on")
            finish(nil)
        }
    }

    /// The controller on top of `view`'s window, which presents.
    static func presenter(for view: UIView) -> UIViewController? {
        guard let window = view.window else { return nil }
        return NSHConfirmation.topmost(in: window)
    }
}

/// Signal Room floating keyboard-docked input card backing `NSHTextPrompt`,
/// Home edit/create modals, and connection credential prompts.
@MainActor
final class SignalInputSheetController: UIViewController, UITextFieldDelegate {
    let sheetTitle: String
    let sheetMessage: String?
    let sheetSymbol: String?
    let placeholderText: String
    let initialText: String
    let confirmTitle: String
    let cancelTitle: String
    let isSecure: Bool
    let contentType: UITextContentType?
    let fieldAccessibilityIdentifier: String
    private let validateHandler: ((String) -> String?)?
    private let confirmHandler: (String) -> Void
    private let cancelHandler: () -> Void

    private(set) var titleLabel = UILabel()
    private(set) var messageLabel: UILabel?
    private(set) var textField = UITextField()
    private(set) var errorLabel = UILabel()
    private(set) var cancelButton = InputPillButton(role: .cancel)
    private(set) var confirmButton = InputPillButton(role: .primary)
    private(set) var isCompleted = false

    private let scrimView = UIView()
    private let cardView = UIView()
    private let grabberView = UIView()
    private let fieldContainer = UIView()
    private var badgeContainer: UIView?
    private var confirmTitleLabel = UILabel()
    private var cancelTitleLabel = UILabel()
    private var hasValidationError = false
    private var hasAnimatedIn = false

    init(title: String,
         message: String?,
         symbol: String?,
         placeholder: String,
         initialText: String,
         confirmTitle: String,
         cancelTitle: String,
         isSecure: Bool,
         contentType: UITextContentType?,
         fieldAccessibilityIdentifier: String,
         validate: ((String) -> String?)?,
         onConfirm: @escaping (String) -> Void,
         onCancel: @escaping () -> Void) {
        self.sheetTitle = title
        self.sheetMessage = message?.isEmpty == false ? message : nil
        self.sheetSymbol = symbol?.isEmpty == false ? symbol : nil
        self.placeholderText = placeholder
        self.initialText = initialText
        self.confirmTitle = confirmTitle
        self.cancelTitle = cancelTitle
        self.isSecure = isSecure
        self.contentType = contentType
        self.fieldAccessibilityIdentifier = fieldAccessibilityIdentifier
        self.validateHandler = validate
        self.confirmHandler = onConfirm
        self.cancelHandler = onCancel
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .overFullScreen
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        view.accessibilityViewIsModal = true
        view.accessibilityIdentifier = "signal-input-sheet"

        setupScrim()
        setupCard()
        buildContent()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: Self, _) in
            self.refreshDynamicLayers()
        }
        refreshDynamicLayers()

        scrimView.alpha = 0
        cardView.alpha = 0
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !hasAnimatedIn else { return }
        hasAnimatedIn = true
        _ = textField.becomeFirstResponder()
        animateIn()
    }

    // MARK: - Actions & Validation

    func triggerConfirm() {
        guard !isCompleted else { return }
        let typed = textField.text ?? ""
        if let reason = validateHandler?(typed), !reason.isEmpty {
            showInlineError(reason)
            return
        }
        isCompleted = true
        textField.resignFirstResponder()
        Haptics.tap()
        dismissSheet { self.confirmHandler(typed) }
    }

    func triggerCancel() {
        guard !isCompleted else { return }
        isCompleted = true
        textField.resignFirstResponder()
        Haptics.tap()
        dismissSheet { self.cancelHandler() }
    }

    /// Closes a withdrawn or superseded prompt cleanly without firing `onCancel`.
    func dismissProgrammatically() {
        guard !isCompleted else { return }
        isCompleted = true
        textField.resignFirstResponder()
        dismissSheet {}
    }

    private func showInlineError(_ message: String) {
        hasValidationError = true
        errorLabel.text = message
        errorLabel.isHidden = false
        Haptics.warning()
        refreshFieldBorder()
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        let anim = CAKeyframeAnimation(keyPath: "transform.translation.x")
        anim.values = [0, -7, 7, -5, 5, -2, 0]
        anim.duration = 0.30
        fieldContainer.layer.add(anim, forKey: "validation-shake")
    }

    @objc private func handleFieldChanged() {
        guard hasValidationError else { return }
        hasValidationError = false
        errorLabel.isHidden = true
        errorLabel.text = nil
        refreshFieldBorder()
    }

    @objc private func handleScrimTap() {
        triggerCancel()
    }

    @objc private func handleCancelTap() {
        triggerCancel()
    }

    @objc private func handleConfirmTap() {
        triggerConfirm()
    }

    @objc private func handlePan(_ recognizer: UIPanGestureRecognizer) {
        let translation = max(0, recognizer.translation(in: cardView).y)
        switch recognizer.state {
        case .changed:
            cardView.transform = CGAffineTransform(translationX: 0, y: translation)
            let progress = min(1, translation / 160)
            scrimView.alpha = 1 - progress * 0.65
        case .ended, .cancelled:
            let velocity = recognizer.velocity(in: cardView).y
            if translation > 72 || velocity > 620 {
                triggerCancel()
            } else {
                UIView.animate(withDuration: 0.24, delay: 0,
                               usingSpringWithDamping: 0.86, initialSpringVelocity: 0.4) {
                    self.cardView.transform = .identity
                    self.scrimView.alpha = 1
                }
            }
        default:
            break
        }
    }

    func textFieldDidBeginEditing(_ textField: UITextField) {
        refreshFieldBorder()
    }

    func textFieldDidEndEditing(_ textField: UITextField) {
        refreshFieldBorder()
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        triggerConfirm()
        return false
    }

    // MARK: - Animations

    private func animateIn() {
        if UIAccessibility.isReduceMotionEnabled {
            cardView.transform = .identity
            UIView.animate(withDuration: 0.14) {
                self.scrimView.alpha = 1
                self.cardView.alpha = 1
            }
            return
        }
        view.layoutIfNeeded()
        cardView.transform = CGAffineTransform(translationX: 0, y: 120)
        UIView.animate(withDuration: 0.25, delay: 0,
                       usingSpringWithDamping: 0.88, initialSpringVelocity: 0.5,
                       options: [.allowUserInteraction]) {
            self.scrimView.alpha = 1
            self.cardView.alpha = 1
            self.cardView.transform = .identity
        }
    }

    private func dismissSheet(completion: @escaping () -> Void) {
        guard presentingViewController != nil else {
            completion()
            return
        }
        let duration: TimeInterval = UIAccessibility.isReduceMotionEnabled ? 0.10 : 0.15
        let offset: CGFloat = UIAccessibility.isReduceMotionEnabled ? 0 : 120
        UIView.animate(withDuration: duration, delay: 0, options: [.curveEaseIn]) {
            self.scrimView.alpha = 0
            self.cardView.alpha = 0
            if offset > 0 {
                self.cardView.transform = CGAffineTransform(translationX: 0, y: offset)
            }
        } completion: { _ in
            self.dismiss(animated: false, completion: completion)
        }
    }

    // MARK: - Layout

    private func setupScrim() {
        scrimView.translatesAutoresizingMaskIntoConstraints = false
        scrimView.backgroundColor = SheetPalette.scrim
        scrimView.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(handleScrimTap)))
        view.addSubview(scrimView)
        NSLayoutConstraint.activate([
            scrimView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scrimView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scrimView.topAnchor.constraint(equalTo: view.topAnchor),
            scrimView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    private func setupCard() {
        cardView.translatesAutoresizingMaskIntoConstraints = false
        cardView.backgroundColor = SheetPalette.surface
        cardView.layer.cornerRadius = 22
        cardView.layer.cornerCurve = .continuous
        cardView.layer.borderWidth = 0.5
        cardView.layer.shadowColor = UIColor.black.cgColor
        cardView.layer.shadowOffset = CGSize(width: 0, height: 10)
        cardView.layer.shadowRadius = 26
        cardView.addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(handlePan)))
        view.addSubview(cardView)

        let preferredWidth = cardView.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -24)
        preferredWidth.priority = .defaultHigh
        NSLayoutConstraint.activate([
            cardView.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 12),
            cardView.trailingAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -12),
            preferredWidth,
            cardView.widthAnchor.constraint(lessThanOrEqualToConstant: 440),
            cardView.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            cardView.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -12),
            cardView.topAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.topAnchor, constant: 32),
        ])

        grabberView.translatesAutoresizingMaskIntoConstraints = false
        grabberView.backgroundColor = SheetPalette.grabber
        grabberView.layer.cornerRadius = 2
        grabberView.isAccessibilityElement = false
        cardView.addSubview(grabberView)
        NSLayoutConstraint.activate([
            grabberView.topAnchor.constraint(equalTo: cardView.topAnchor, constant: 9),
            grabberView.centerXAnchor.constraint(equalTo: cardView.centerXAnchor),
            grabberView.widthAnchor.constraint(equalToConstant: 36),
            grabberView.heightAnchor.constraint(equalToConstant: 4),
        ])
    }

    private func buildContent() {
        let rootStack = UIStackView()
        rootStack.translatesAutoresizingMaskIntoConstraints = false
        rootStack.axis = .vertical
        rootStack.spacing = 14
        cardView.addSubview(rootStack)
        NSLayoutConstraint.activate([
            rootStack.topAnchor.constraint(equalTo: grabberView.bottomAnchor, constant: 12),
            rootStack.leadingAnchor.constraint(equalTo: cardView.leadingAnchor, constant: 16),
            rootStack.trailingAnchor.constraint(equalTo: cardView.trailingAnchor, constant: -16),
            rootStack.bottomAnchor.constraint(equalTo: cardView.bottomAnchor, constant: -16),
        ])

        let headerRow = UIStackView()
        headerRow.axis = .horizontal
        headerRow.alignment = .top
        headerRow.spacing = 12

        if let sheetSymbol {
            let badge = UIView()
            badge.translatesAutoresizingMaskIntoConstraints = false
            badge.layer.cornerRadius = 10
            badge.layer.cornerCurve = .continuous
            badge.layer.borderWidth = 0.5
            badge.backgroundColor = SheetPalette.primarySoft
            NSLayoutConstraint.activate([
                badge.widthAnchor.constraint(equalToConstant: 36),
                badge.heightAnchor.constraint(equalToConstant: 36),
            ])
            let imageView = UIImageView(
                image: UIImage(systemName: sheetSymbol,
                               withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold)))
            imageView.translatesAutoresizingMaskIntoConstraints = false
            imageView.contentMode = .scaleAspectFit
            imageView.tintColor = SheetPalette.accentText
            badge.addSubview(imageView)
            NSLayoutConstraint.activate([
                imageView.centerXAnchor.constraint(equalTo: badge.centerXAnchor),
                imageView.centerYAnchor.constraint(equalTo: badge.centerYAnchor),
            ])
            badgeContainer = badge
            headerRow.addArrangedSubview(badge)
        }

        let headerTextStack = UIStackView()
        headerTextStack.axis = .vertical
        headerTextStack.alignment = .leading
        headerTextStack.spacing = 4

        titleLabel.text = sheetTitle
        titleLabel.font = .systemFont(ofSize: 17, weight: .semibold)
        titleLabel.textColor = SheetPalette.primary
        titleLabel.numberOfLines = 2
        titleLabel.accessibilityIdentifier = "signal-input-title"
        headerTextStack.addArrangedSubview(titleLabel)

        if let sheetMessage {
            let label = UILabel()
            label.text = sheetMessage
            label.font = .systemFont(ofSize: 14, weight: .regular)
            label.textColor = SheetPalette.secondary
            label.numberOfLines = 0
            label.accessibilityIdentifier = "signal-input-message"
            messageLabel = label
            headerTextStack.addArrangedSubview(label)
        }
        headerRow.addArrangedSubview(headerTextStack)
        rootStack.addArrangedSubview(headerRow)

        fieldContainer.translatesAutoresizingMaskIntoConstraints = false
        fieldContainer.backgroundColor = SheetPalette.inputBackground
        fieldContainer.layer.cornerRadius = 12
        fieldContainer.layer.cornerCurve = .continuous

        textField.translatesAutoresizingMaskIntoConstraints = false
        textField.text = initialText
        textField.attributedPlaceholder = NSAttributedString(
            string: placeholderText,
            attributes: [.foregroundColor: SheetPalette.secondary.withAlphaComponent(0.75)])
        textField.font = .systemFont(ofSize: 16, weight: .regular)
        textField.textColor = SheetPalette.primary
        textField.tintColor = SheetPalette.accentSolid
        textField.clearButtonMode = .whileEditing
        textField.autocorrectionType = .no
        textField.autocapitalizationType = .none
        textField.isSecureTextEntry = isSecure
        if let contentType { textField.textContentType = contentType }
        textField.returnKeyType = .done
        textField.accessibilityIdentifier = fieldAccessibilityIdentifier
        textField.delegate = self
        textField.addTarget(self, action: #selector(handleFieldChanged), for: .editingChanged)
        fieldContainer.addSubview(textField)
        NSLayoutConstraint.activate([
            fieldContainer.heightAnchor.constraint(greaterThanOrEqualToConstant: 48),
            textField.topAnchor.constraint(equalTo: fieldContainer.topAnchor, constant: 10),
            textField.bottomAnchor.constraint(equalTo: fieldContainer.bottomAnchor, constant: -10),
            textField.leadingAnchor.constraint(equalTo: fieldContainer.leadingAnchor, constant: 14),
            textField.trailingAnchor.constraint(equalTo: fieldContainer.trailingAnchor, constant: -10),
        ])
        rootStack.addArrangedSubview(fieldContainer)

        errorLabel.font = .systemFont(ofSize: 13, weight: .medium)
        errorLabel.textColor = SheetPalette.destructiveText
        errorLabel.numberOfLines = 0
        errorLabel.isHidden = true
        errorLabel.accessibilityIdentifier = "signal-input-error"
        rootStack.addArrangedSubview(errorLabel)

        let buttonRow = UIStackView()
        buttonRow.axis = .horizontal
        buttonRow.distribution = .fillEqually
        buttonRow.spacing = 10

        cancelButton.accessibilityLabel = cancelTitle
        cancelButton.accessibilityTraits = [.button]
        cancelButton.accessibilityIdentifier = "signal-input-cancel"
        cancelButton.addTarget(self, action: #selector(handleCancelTap), for: .touchUpInside)
        cancelTitleLabel.translatesAutoresizingMaskIntoConstraints = false
        cancelTitleLabel.text = cancelTitle
        cancelTitleLabel.font = .systemFont(ofSize: 16, weight: .semibold)
        cancelTitleLabel.textColor = SheetPalette.primary
        cancelTitleLabel.textAlignment = .center
        cancelTitleLabel.isUserInteractionEnabled = false
        cancelButton.addSubview(cancelTitleLabel)
        NSLayoutConstraint.activate([
            cancelButton.heightAnchor.constraint(greaterThanOrEqualToConstant: 48),
            cancelTitleLabel.centerYAnchor.constraint(equalTo: cancelButton.centerYAnchor),
            cancelTitleLabel.leadingAnchor.constraint(equalTo: cancelButton.leadingAnchor, constant: 12),
            cancelTitleLabel.trailingAnchor.constraint(equalTo: cancelButton.trailingAnchor, constant: -12),
        ])

        confirmButton.accessibilityLabel = confirmTitle
        confirmButton.accessibilityTraits = [.button]
        confirmButton.accessibilityIdentifier = "signal-input-confirm"
        confirmButton.addTarget(self, action: #selector(handleConfirmTap), for: .touchUpInside)
        confirmTitleLabel.translatesAutoresizingMaskIntoConstraints = false
        confirmTitleLabel.text = confirmTitle
        confirmTitleLabel.font = .systemFont(ofSize: 16, weight: .semibold)
        confirmTitleLabel.textColor = SheetPalette.onAccent(SheetPalette.accentSolid)
        confirmTitleLabel.textAlignment = .center
        confirmTitleLabel.isUserInteractionEnabled = false
        confirmButton.addSubview(confirmTitleLabel)
        NSLayoutConstraint.activate([
            confirmButton.heightAnchor.constraint(greaterThanOrEqualToConstant: 48),
            confirmTitleLabel.centerYAnchor.constraint(equalTo: confirmButton.centerYAnchor),
            confirmTitleLabel.leadingAnchor.constraint(equalTo: confirmButton.leadingAnchor, constant: 12),
            confirmTitleLabel.trailingAnchor.constraint(equalTo: confirmButton.trailingAnchor, constant: -12),
        ])

        buttonRow.addArrangedSubview(cancelButton)
        buttonRow.addArrangedSubview(confirmButton)
        rootStack.addArrangedSubview(buttonRow)
    }

    private func refreshFieldBorder() {
        if hasValidationError {
            fieldContainer.layer.borderWidth = 1.2
            fieldContainer.layer.borderColor = SheetPalette.destructive.resolvedColor(with: traitCollection).cgColor
        } else if textField.isFirstResponder {
            fieldContainer.layer.borderWidth = 1.2
            fieldContainer.layer.borderColor = SheetPalette.accentSolid.resolvedColor(with: traitCollection).cgColor
        } else {
            fieldContainer.layer.borderWidth = 0.5
            fieldContainer.layer.borderColor = SheetPalette.hairline.resolvedColor(with: traitCollection).cgColor
        }
    }

    private func refreshDynamicLayers() {
        cardView.layer.borderColor = SheetPalette.borderStrong.resolvedColor(with: traitCollection).cgColor
        cardView.layer.shadowOpacity = traitCollection.userInterfaceStyle == .light ? 0.14 : 0.45
        badgeContainer?.layer.borderColor = SheetPalette.primaryBorder.resolvedColor(with: traitCollection).cgColor
        cancelButton.refreshAppearance()
        confirmButton.refreshAppearance()
        confirmTitleLabel.textColor = SheetPalette.onAccent(SheetPalette.accentSolid)
        refreshFieldBorder()
    }
}

/// Interactive pill button inside `SignalInputSheetController`.
@MainActor
final class InputPillButton: UIButton {
    enum Role { case primary, cancel }

    private let buttonRole: Role

    init(role: Role) {
        self.buttonRole = role
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        layer.cornerRadius = 14
        layer.cornerCurve = .continuous
        refreshAppearance()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override var isHighlighted: Bool {
        didSet {
            UIView.animate(withDuration: 0.10) {
                self.alpha = self.isHighlighted ? 0.80 : 1.0
                self.transform = self.isHighlighted ? CGAffineTransform(scaleX: 0.985, y: 0.985) : .identity
            }
        }
    }

    func refreshAppearance() {
        switch buttonRole {
        case .primary:
            backgroundColor = SheetPalette.accentSolid
            layer.borderWidth = 0
            layer.borderColor = nil
        case .cancel:
            backgroundColor = SheetPalette.cancelButton
            layer.borderWidth = 0.5
            layer.borderColor = SheetPalette.hairline.resolvedColor(with: traitCollection).cgColor
        }
    }
}

extension TextPromptQuestion {
    /// What `message` asks (`{"ev": "prompt", "id", "title", "message",
    /// "placeholder", "text", "confirm", "cancel"}`), for a screen whose
    /// events don't cross the page bridge yet (the terminal's); nil when it
    /// is not a prompt.
    init?(_ message: [String: Any]) {
        guard message["ev"] as? String == "prompt",
              let id = (message["id"] as? NSNumber).flatMap({ UInt32(exactly: $0.int64Value) }),
              let title = message["title"] as? String,
              let confirm = message["confirm"] as? String,
              let cancel = message["cancel"] as? String else { return nil }
        self.init(id: id, title: title, message: message["message"] as? String,
                  placeholder: message["placeholder"] as? String ?? "", text: message["text"] as? String ?? "",
                  confirm: confirm, cancel: cancel)
    }
}
