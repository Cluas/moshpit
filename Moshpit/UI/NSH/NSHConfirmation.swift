import SwiftUI
import UIKit

/// A Signal Room floating bottom sheet confirmation / action card presented
/// cleanly above the screen (replacing UIKit's `.actionSheet` popover bubble
/// and SwiftUI's `.confirmationDialog`), adaptive to light and dark mode.
@MainActor
enum NSHConfirmation {
    struct Action {
        var title: String
        var subtitle: String? = nil
        var symbol: String? = nil
        var badge: String? = nil
        var badgeIsAttention = false
        var destructive = false
        var run: () -> Void
    }

    /// Builds a `SignalSheetController` for presentation or inspection in unit tests.
    static func makeController(title: String,
                               message: String? = nil,
                               context: String? = nil,
                               symbol: String? = nil,
                               isDestructiveHeader: Bool? = nil,
                               actions: [Action],
                               cancelTitle: String = String(localized: "Cancel"),
                               cancel: @escaping () -> Void) -> SignalSheetController {
        let destructive = isDestructiveHeader ?? actions.contains { $0.destructive }
        let resolvedSymbol = symbol ?? (destructive ? "exclamationmark.triangle.fill" : nil)
        return SignalSheetController(
            title: title,
            message: message,
            context: context,
            symbol: resolvedSymbol,
            isDestructiveHeader: destructive,
            actions: actions,
            cancelTitle: cancelTitle,
            cancel: cancel)
    }

    /// Presents the floating bottom sheet over `source`'s, `page`'s, or the
    /// active key window once any dismissing menu/presentation finishes leaving.
    @discardableResult
    static func present(title: String,
                        message: String? = nil,
                        context: String? = nil,
                        symbol: String? = nil,
                        isDestructiveHeader: Bool? = nil,
                        actions: [Action],
                        cancelTitle: String = String(localized: "Cancel"),
                        from source: UIView?,
                        over page: UIView?,
                        in targetWindow: UIWindow? = nil,
                        cancel: @escaping () -> Void) -> Bool {
        let window = targetWindow ?? source?.window ?? page?.window ?? activeKeyWindow()
        guard let window else { return false }
        let sheet = makeController(
            title: title,
            message: message,
            context: context,
            symbol: symbol,
            isDestructiveHeader: isDestructiveHeader,
            actions: actions,
            cancelTitle: cancelTitle,
            cancel: cancel)
        Task { @MainActor in
            // Wait up to 1s for the triggering UIContextMenu or sheet dismissal to settle.
            for _ in 0..<20 {
                let top = topmost(in: window)
                if !(top?.isBeingDismissed ?? false), !(top?.isBeingPresented ?? false) { break }
                try? await Task.sleep(for: .milliseconds(50))
            }
            guard let top = topmost(in: window) else { return cancel() }
            top.present(sheet, animated: false)
        }
        return true
    }

    /// The active foreground key window when neither `source` nor `page` is supplied.
    static func activeKeyWindow() -> UIWindow? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let foreground = scenes.filter { $0.activationState == .foregroundActive }
        let pool = foreground.isEmpty ? scenes : foreground
        if let key = pool.flatMap(\.windows).first(where: { $0.isKeyWindow && !$0.isHidden }) {
            return key
        }
        return pool.flatMap(\.windows).first(where: { !$0.isHidden })
    }

    /// The view controller on top of `window`'s presentations.
    static func topmost(in window: UIWindow) -> UIViewController? {
        var top = window.rootViewController
        while let next = top?.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }
}

/// Signal Room floating bottom sheet backing `NSHConfirmation`.
@MainActor
final class SignalSheetController: UIViewController {
    let sheetTitle: String
    let sheetMessage: String?
    let sheetContext: String?
    let sheetSymbol: String?
    let isDestructiveHeader: Bool
    let sheetActions: [NSHConfirmation.Action]
    let cancelTitle: String
    private let cancelHandler: () -> Void

    private(set) var actionButtons: [UIButton] = []
    private(set) var cancelButton = UIButton(type: .custom)
    private(set) var titleLabel = UILabel()
    private(set) var contextLabel: UILabel?
    private(set) var messageLabel: UILabel?

    private let scrimView = UIView()
    private let cardView = UIView()
    private let grabberView = UIView()
    private var badgeContainer: UIView?
    private var badgeIconView: UIImageView?
    private var contextCapsule: UIView?
    private var hairlineTargetViews: [() -> Void] = []
    private var completed = false
    private var hasAnimatedIn = false

    init(title: String,
         message: String?,
         context: String?,
         symbol: String?,
         isDestructiveHeader: Bool,
         actions: [NSHConfirmation.Action],
         cancelTitle: String,
         cancel: @escaping () -> Void) {
        self.sheetTitle = title
        self.sheetMessage = message?.isEmpty == false ? message : nil
        self.sheetContext = context?.isEmpty == false ? context : nil
        self.sheetSymbol = symbol?.isEmpty == false ? symbol : nil
        self.isDestructiveHeader = isDestructiveHeader
        self.sheetActions = actions
        self.cancelTitle = cancelTitle
        self.cancelHandler = cancel
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .overFullScreen
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        view.accessibilityViewIsModal = true
        view.accessibilityIdentifier = "signal-sheet"

        setupScrim()
        setupCard()
        buildHeaderAndActions()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: Self, _) in
            self.refreshDynamicLayers()
        }
        refreshDynamicLayers()

        // Start offscreen until viewDidAppear animates the sheet in cleanly.
        scrimView.alpha = 0
        cardView.alpha = 0
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !hasAnimatedIn else { return }
        hasAnimatedIn = true
        animateIn()
    }

    // MARK: - Actions & Dismissal

    func triggerAction(at index: Int) {
        guard !completed, sheetActions.indices.contains(index) else { return }
        completed = true
        let action = sheetActions[index]
        if action.destructive {
            Haptics.warning()
        } else {
            Haptics.tap()
        }
        dismissSheet { action.run() }
    }

    func triggerCancel() {
        guard !completed else { return }
        completed = true
        Haptics.tap()
        dismissSheet { self.cancelHandler() }
    }

    @objc private func handleScrimTap() {
        triggerCancel()
    }

    @objc private func handleActionTap(_ sender: UIButton) {
        triggerAction(at: sender.tag)
    }

    @objc private func handleCancelTap() {
        triggerCancel()
    }

    @objc private func handlePan(_ recognizer: UIPanGestureRecognizer) {
        let translation = max(0, recognizer.translation(in: cardView).y)
        switch recognizer.state {
        case .changed:
            cardView.transform = CGAffineTransform(translationX: 0, y: translation)
            let progress = min(1, translation / 180)
            scrimView.alpha = 1 - progress * 0.65
        case .ended, .cancelled:
            let velocity = recognizer.velocity(in: cardView).y
            if translation > 76 || velocity > 650 {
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
        let offset = max(cardView.bounds.height + 24, 180)
        cardView.transform = CGAffineTransform(translationX: 0, y: offset)
        UIView.animate(withDuration: 0.26, delay: 0,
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
        let duration: TimeInterval = UIAccessibility.isReduceMotionEnabled ? 0.10 : 0.16
        let offset = UIAccessibility.isReduceMotionEnabled ? 0 : max(cardView.bounds.height + 24, 140)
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

    // MARK: - Layout Setup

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

        let leading = cardView.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 12)
        let trailing = cardView.trailingAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -12)
        let preferredWidth = cardView.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -24)
        preferredWidth.priority = .defaultHigh
        let maxWidth = cardView.widthAnchor.constraint(lessThanOrEqualToConstant: 440)
        let bottomPin = cardView.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -8)
        let topLimit = cardView.topAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.topAnchor, constant: 48)
        NSLayoutConstraint.activate([
            leading,
            trailing,
            preferredWidth,
            maxWidth,
            cardView.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            bottomPin,
            topLimit,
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

    private func buildHeaderAndActions() {
        let rootStack = UIStackView()
        rootStack.translatesAutoresizingMaskIntoConstraints = false
        rootStack.axis = .vertical
        rootStack.spacing = 16
        cardView.addSubview(rootStack)
        NSLayoutConstraint.activate([
            rootStack.topAnchor.constraint(equalTo: grabberView.bottomAnchor, constant: 12),
            rootStack.leadingAnchor.constraint(equalTo: cardView.leadingAnchor, constant: 16),
            rootStack.trailingAnchor.constraint(equalTo: cardView.trailingAnchor, constant: -16),
            rootStack.bottomAnchor.constraint(equalTo: cardView.bottomAnchor, constant: -16),
        ])

        // Header block: optional icon badge + title + optional monospaced context + message.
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
            badge.backgroundColor = isDestructiveHeader ? SheetPalette.destructiveSoft : SheetPalette.primarySoft
            NSLayoutConstraint.activate([
                badge.widthAnchor.constraint(equalToConstant: 36),
                badge.heightAnchor.constraint(equalToConstant: 36),
            ])
            let imageView = UIImageView(
                image: UIImage(systemName: sheetSymbol,
                               withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold)))
            imageView.translatesAutoresizingMaskIntoConstraints = false
            imageView.contentMode = .scaleAspectFit
            imageView.tintColor = isDestructiveHeader ? SheetPalette.destructiveText : SheetPalette.accentText
            badge.addSubview(imageView)
            NSLayoutConstraint.activate([
                imageView.centerXAnchor.constraint(equalTo: badge.centerXAnchor),
                imageView.centerYAnchor.constraint(equalTo: badge.centerYAnchor),
            ])
            badgeContainer = badge
            badgeIconView = imageView
            hairlineTargetViews.append { [weak self, weak badge] in
                guard let self, let badge else { return }
                let color = self.isDestructiveHeader ? SheetPalette.destructiveBorder : SheetPalette.primaryBorder
                badge.layer.borderColor = color.resolvedColor(with: self.traitCollection).cgColor
            }
            headerRow.addArrangedSubview(badge)
        }

        let headerTextStack = UIStackView()
        headerTextStack.axis = .vertical
        headerTextStack.alignment = .leading
        headerTextStack.spacing = 6

        titleLabel.text = sheetTitle
        titleLabel.font = .systemFont(ofSize: 17, weight: .semibold)
        titleLabel.textColor = SheetPalette.primary
        titleLabel.numberOfLines = 2
        titleLabel.accessibilityIdentifier = "signal-sheet-title"
        headerTextStack.addArrangedSubview(titleLabel)

        if let sheetContext {
            let capsule = UIView()
            capsule.translatesAutoresizingMaskIntoConstraints = false
            capsule.backgroundColor = SheetPalette.contextBackground
            capsule.layer.cornerRadius = 7
            capsule.layer.cornerCurve = .continuous
            capsule.layer.borderWidth = 0.5

            let label = UILabel()
            label.translatesAutoresizingMaskIntoConstraints = false
            label.text = sheetContext
            label.font = .monospacedSystemFont(ofSize: 12, weight: .medium)
            label.textColor = SheetPalette.secondary
            label.numberOfLines = 2
            label.lineBreakMode = .byTruncatingMiddle
            label.accessibilityIdentifier = "signal-sheet-context"
            capsule.addSubview(label)
            NSLayoutConstraint.activate([
                label.topAnchor.constraint(equalTo: capsule.topAnchor, constant: 4),
                label.bottomAnchor.constraint(equalTo: capsule.bottomAnchor, constant: -4),
                label.leadingAnchor.constraint(equalTo: capsule.leadingAnchor, constant: 8),
                label.trailingAnchor.constraint(equalTo: capsule.trailingAnchor, constant: -8),
            ])
            contextLabel = label
            contextCapsule = capsule
            hairlineTargetViews.append { [weak self, weak capsule] in
                guard let self, let capsule else { return }
                capsule.layer.borderColor = SheetPalette.hairline.resolvedColor(with: self.traitCollection).cgColor
            }
            headerTextStack.addArrangedSubview(capsule)
        }

        if let sheetMessage {
            let msg = UILabel()
            msg.text = sheetMessage
            msg.font = .systemFont(ofSize: 14, weight: .regular)
            msg.textColor = SheetPalette.secondary
            msg.numberOfLines = 0
            msg.accessibilityIdentifier = "signal-sheet-message"
            messageLabel = msg
            headerTextStack.addArrangedSubview(msg)
        }

        headerRow.addArrangedSubview(headerTextStack)

        let headerInset = UIView()
        headerInset.translatesAutoresizingMaskIntoConstraints = false
        headerRow.translatesAutoresizingMaskIntoConstraints = false
        headerInset.addSubview(headerRow)
        NSLayoutConstraint.activate([
            headerRow.topAnchor.constraint(equalTo: headerInset.topAnchor),
            headerRow.bottomAnchor.constraint(equalTo: headerInset.bottomAnchor),
            headerRow.leadingAnchor.constraint(equalTo: headerInset.leadingAnchor, constant: 4),
            headerRow.trailingAnchor.constraint(equalTo: headerInset.trailingAnchor, constant: -4),
        ])
        rootStack.addArrangedSubview(headerInset)

        // Action list + Cancel group.
        let buttonGroup = UIStackView()
        buttonGroup.axis = .vertical
        buttonGroup.spacing = 8

        let isSingleDestructiveConfirm = sheetActions.count == 1
            && sheetActions[0].destructive
            && sheetActions[0].subtitle == nil
            && sheetActions[0].badge == nil

        let actionsStack = UIStackView()
        actionsStack.axis = .vertical
        actionsStack.spacing = 8

        actionButtons = sheetActions.enumerated().map { index, action in
            let style: SheetActionButton.Style = if isSingleDestructiveConfirm {
                .solidDestructive
            } else if action.destructive {
                .softDestructive
            } else {
                .secondary
            }
            let button = makeActionButton(action: action, index: index, style: style)
            actionsStack.addArrangedSubview(button)
            return button
        }

        if sheetActions.count > 5 {
            let scroll = UIScrollView()
            scroll.translatesAutoresizingMaskIntoConstraints = false
            scroll.showsVerticalScrollIndicator = true
            actionsStack.translatesAutoresizingMaskIntoConstraints = false
            scroll.addSubview(actionsStack)
            NSLayoutConstraint.activate([
                actionsStack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
                actionsStack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
                actionsStack.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
                actionsStack.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
                actionsStack.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor),
            ])
            let matchContent = scroll.heightAnchor.constraint(equalTo: actionsStack.heightAnchor)
            matchContent.priority = .defaultHigh
            let maxHeight = scroll.heightAnchor.constraint(lessThanOrEqualToConstant: 320)
            NSLayoutConstraint.activate([matchContent, maxHeight])
            buttonGroup.addArrangedSubview(scroll)
        } else {
            buttonGroup.addArrangedSubview(actionsStack)
        }

        cancelButton = makeCancelButton(title: cancelTitle)
        buttonGroup.addArrangedSubview(cancelButton)
        rootStack.addArrangedSubview(buttonGroup)
    }

    private func makeActionButton(action: NSHConfirmation.Action,
                                  index: Int,
                                  style: SheetActionButton.Style) -> SheetActionButton {
        let button = SheetActionButton(style: style)
        button.tag = index
        button.accessibilityLabel = action.title
        button.accessibilityValue = [action.subtitle, action.badge]
            .compactMap { $0 }
            .joined(separator: ", ")
        button.accessibilityTraits = [.button]
        button.accessibilityIdentifier = "signal-sheet-action-\(index)"
        button.addTarget(self, action: #selector(handleActionTap(_:)), for: .touchUpInside)

        let row = UIStackView()
        row.translatesAutoresizingMaskIntoConstraints = false
        row.axis = .horizontal
        row.alignment = .center
        row.spacing = 10
        row.isUserInteractionEnabled = false

        let isCenteredSimple = action.subtitle == nil && action.badge == nil
        let fgColor = switch style {
        case .solidDestructive: UIColor.white
        case .softDestructive: SheetPalette.destructiveText
        case .secondary, .cancel: SheetPalette.primary
        }

        if isCenteredSimple {
            let centerStack = UIStackView()
            centerStack.axis = .horizontal
            centerStack.alignment = .center
            centerStack.spacing = 8
            if style != .solidDestructive, let symbol = action.symbol {
                let iv = UIImageView(
                    image: UIImage(systemName: symbol,
                                   withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold)))
                iv.tintColor = fgColor
                iv.contentMode = .scaleAspectFit
                centerStack.addArrangedSubview(iv)
            }
            let titleLbl = UILabel()
            titleLbl.text = action.title
            titleLbl.font = .systemFont(ofSize: 16, weight: .semibold)
            titleLbl.textColor = fgColor
            centerStack.addArrangedSubview(titleLbl)

            let spacerL = UIView()
            let spacerR = UIView()
            row.addArrangedSubview(spacerL)
            row.addArrangedSubview(centerStack)
            row.addArrangedSubview(spacerR)
            spacerL.widthAnchor.constraint(equalTo: spacerR.widthAnchor).isActive = true
        } else {
            if style != .solidDestructive, let symbol = action.symbol {
                let iv = UIImageView(
                    image: UIImage(systemName: symbol,
                                   withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold)))
                iv.tintColor = action.badgeIsAttention ? SheetPalette.warningText : fgColor
                iv.contentMode = .scaleAspectFit
                iv.widthAnchor.constraint(equalToConstant: 20).isActive = true
                row.addArrangedSubview(iv)
            }

            let textStack = UIStackView()
            textStack.axis = .vertical
            textStack.alignment = .leading
            textStack.spacing = 2
            let titleLbl = UILabel()
            titleLbl.text = action.title
            titleLbl.font = .systemFont(ofSize: 15.5, weight: .semibold)
            titleLbl.textColor = fgColor
            titleLbl.lineBreakMode = .byTruncatingTail
            textStack.addArrangedSubview(titleLbl)

            if let subtitle = action.subtitle, !subtitle.isEmpty {
                let subLbl = UILabel()
                subLbl.text = subtitle
                subLbl.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
                subLbl.textColor = style == .solidDestructive ? UIColor.white.withAlphaComponent(0.85) : SheetPalette.secondary
                subLbl.lineBreakMode = .byTruncatingMiddle
                textStack.addArrangedSubview(subLbl)
            }
            row.addArrangedSubview(textStack)

            if let badge = action.badge, !badge.isEmpty {
                let pill = UIView()
                pill.translatesAutoresizingMaskIntoConstraints = false
                pill.layer.cornerRadius = 9
                pill.layer.cornerCurve = .continuous
                pill.backgroundColor = action.badgeIsAttention ? SheetPalette.warningSoft : SheetPalette.contextBackground
                let badgeLbl = UILabel()
                badgeLbl.translatesAutoresizingMaskIntoConstraints = false
                badgeLbl.text = badge
                badgeLbl.font = .systemFont(ofSize: 12, weight: .semibold)
                badgeLbl.textColor = action.badgeIsAttention ? SheetPalette.warningText : SheetPalette.secondary
                pill.addSubview(badgeLbl)
                NSLayoutConstraint.activate([
                    badgeLbl.topAnchor.constraint(equalTo: pill.topAnchor, constant: 4),
                    badgeLbl.bottomAnchor.constraint(equalTo: pill.bottomAnchor, constant: -4),
                    badgeLbl.leadingAnchor.constraint(equalTo: pill.leadingAnchor, constant: 8),
                    badgeLbl.trailingAnchor.constraint(equalTo: pill.trailingAnchor, constant: -8),
                ])
                pill.setContentHuggingPriority(.required, for: .horizontal)
                pill.setContentCompressionResistancePriority(.required, for: .horizontal)
                row.addArrangedSubview(pill)
            }
        }

        button.addSubview(row)
        NSLayoutConstraint.activate([
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 48),
            row.topAnchor.constraint(equalTo: button.topAnchor, constant: 10),
            row.bottomAnchor.constraint(equalTo: button.bottomAnchor, constant: -10),
            row.leadingAnchor.constraint(equalTo: button.leadingAnchor, constant: 14),
            row.trailingAnchor.constraint(equalTo: button.trailingAnchor, constant: -14),
        ])
        hairlineTargetViews.append { [weak button] in button?.refreshBorder() }
        return button
    }

    private func makeCancelButton(title: String) -> SheetActionButton {
        let button = SheetActionButton(style: .cancel)
        button.accessibilityLabel = title
        button.accessibilityTraits = [.button]
        button.accessibilityIdentifier = "signal-sheet-cancel"
        button.addTarget(self, action: #selector(handleCancelTap), for: .touchUpInside)

        let label = UILabel()
        label.translatesAutoresizingMaskIntoConstraints = false
        label.text = title
        label.font = .systemFont(ofSize: 16, weight: .semibold)
        label.textColor = SheetPalette.primary
        label.textAlignment = .center
        label.isUserInteractionEnabled = false
        button.addSubview(label)
        NSLayoutConstraint.activate([
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 48),
            label.centerYAnchor.constraint(equalTo: button.centerYAnchor),
            label.leadingAnchor.constraint(equalTo: button.leadingAnchor, constant: 14),
            label.trailingAnchor.constraint(equalTo: button.trailingAnchor, constant: -14),
        ])
        hairlineTargetViews.append { [weak button] in button?.refreshBorder() }
        return button
    }

    private func refreshDynamicLayers() {
        cardView.layer.borderColor = SheetPalette.borderStrong.resolvedColor(with: traitCollection).cgColor
        cardView.layer.shadowOpacity = traitCollection.userInterfaceStyle == .light ? 0.14 : 0.45
        hairlineTargetViews.forEach { $0() }
    }
}

/// Interactive pill button inside `SignalSheetController`.
private final class SheetActionButton: UIButton {
    enum Style {
        case solidDestructive
        case softDestructive
        case secondary
        case cancel
    }

    private let sheetStyle: Style

    init(style: Style) {
        self.sheetStyle = style
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        layer.cornerRadius = 14
        layer.cornerCurve = .continuous
        layer.borderWidth = style == .solidDestructive ? 0 : 0.5
        backgroundColor = baseColor
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    private var baseColor: UIColor {
        switch sheetStyle {
        case .solidDestructive: SheetPalette.destructive
        case .softDestructive: SheetPalette.destructiveSoft
        case .secondary: SheetPalette.secondaryButton
        case .cancel: SheetPalette.cancelButton
        }
    }

    override var isHighlighted: Bool {
        didSet {
            UIView.animate(withDuration: 0.10) {
                self.alpha = self.isHighlighted ? 0.78 : 1.0
                self.transform = self.isHighlighted ? CGAffineTransform(scaleX: 0.985, y: 0.985) : .identity
            }
        }
    }

    func refreshBorder() {
        guard sheetStyle != .solidDestructive else { return }
        let border: UIColor = sheetStyle == .softDestructive ? SheetPalette.destructiveBorder : SheetPalette.hairline
        layer.borderColor = border.resolvedColor(with: traitCollection).cgColor
    }
}

/// Semantic colors matching `ui/src/ui/tokens.rs` across light and dark appearances.
enum SheetPalette {
    static let scrim = UIColor(
        light: UIColor.black.withAlphaComponent(0.34),
        dark: UIColor.black.withAlphaComponent(0.52))
    static let surface = UIColor(
        light: UIColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1),
        dark: UIColor(red: 0x17 / 255, green: 0x1A / 255, blue: 0x22 / 255, alpha: 1))
    static let grabber = UIColor(
        light: UIColor(red: 0x16 / 255, green: 0x17 / 255, blue: 0x1B / 255, alpha: 0.18),
        dark: UIColor.white.withAlphaComponent(0.22))
    static let primary = InkUI.primary
    static let secondary = InkUI.secondary
    static let borderStrong = UIColor(
        light: UIColor(red: 0x16 / 255, green: 0x17 / 255, blue: 0x1B / 255, alpha: 0.16),
        dark: UIColor.white.withAlphaComponent(0.15))
    static let hairline = UIColor(
        light: UIColor(red: 0x16 / 255, green: 0x17 / 255, blue: 0x1B / 255, alpha: 0.10),
        dark: UIColor.white.withAlphaComponent(0.09))
    static let contextBackground = UIColor(
        light: UIColor(red: 0xEC / 255, green: 0xEB / 255, blue: 0xE6 / 255, alpha: 1),
        dark: UIColor(red: 0x1E / 255, green: 0x22 / 255, blue: 0x2A / 255, alpha: 1))
    static let inputBackground = UIColor(
        light: UIColor(red: 0xF3 / 255, green: 0xF2 / 255, blue: 0xEE / 255, alpha: 1),
        dark: UIColor(red: 0x1E / 255, green: 0x22 / 255, blue: 0x2A / 255, alpha: 1))
    static var accentSolid: UIColor {
        UIColor(Ink.accent)
    }
    static func onAccent(_ accent: UIColor) -> UIColor {
        var (r, g, b, a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        accent.getRed(&r, green: &g, blue: &b, alpha: &a)
        let clamp = { (v: CGFloat) in min(1, max(0, Double(v))) }
        let bg = (clamp(r), clamp(g), clamp(b))
        if InkContrast.contrast((1, 1, 1), bg) >= 4.5 { return .white }
        let ink = (0x16 / 255.0, 0x17 / 255.0, 0x1B / 255.0)
        if InkContrast.contrast(ink, bg) >= 4.5 {
            return UIColor(red: ink.0, green: ink.1, blue: ink.2, alpha: 1)
        }
        return InkContrast.contrast((1, 1, 1), bg) > InkContrast.contrast((0, 0, 0), bg)
            ? .white
            : .black
    }
    static let secondaryButton = UIColor(
        light: UIColor(red: 0xF1 / 255, green: 0xF0 / 255, blue: 0xEC / 255, alpha: 1),
        dark: UIColor(red: 0x20 / 255, green: 0x24 / 255, blue: 0x2E / 255, alpha: 1))
    static let cancelButton = UIColor(
        light: UIColor(red: 0xE7 / 255, green: 0xE6 / 255, blue: 0xE1 / 255, alpha: 1),
        dark: UIColor(red: 0x26 / 255, green: 0x2A / 255, blue: 0x33 / 255, alpha: 1))
    static let destructive = UIColor(
        light: UIColor(red: 0xD9 / 255, green: 0x3A / 255, blue: 0x3F / 255, alpha: 1),
        dark: UIColor(red: 0xE5 / 255, green: 0x48 / 255, blue: 0x4D / 255, alpha: 1))
    static let destructiveText = UIColor(
        light: UIColor(red: 0xBC / 255, green: 0x26 / 255, blue: 0x2C / 255, alpha: 1),
        dark: UIColor(red: 0xFF / 255, green: 0x7B / 255, blue: 0x7B / 255, alpha: 1))
    static let destructiveSoft = UIColor(
        light: UIColor(red: 0xD9 / 255, green: 0x3A / 255, blue: 0x3F / 255, alpha: 0.12),
        dark: UIColor(red: 0xE5 / 255, green: 0x48 / 255, blue: 0x4D / 255, alpha: 0.18))
    static let destructiveBorder = UIColor(
        light: UIColor(red: 0xD9 / 255, green: 0x3A / 255, blue: 0x3F / 255, alpha: 0.24),
        dark: UIColor(red: 0xE5 / 255, green: 0x48 / 255, blue: 0x4D / 255, alpha: 0.28))
    static var primarySoft: UIColor {
        UIColor(Ink.accent).withAlphaComponent(0.14)
    }
    static var primaryBorder: UIColor {
        UIColor(Ink.accent).withAlphaComponent(0.26)
    }
    static var accentText: UIColor {
        UIColor(Ink.accentText)
    }
    static let warningSoft = UIColor(
        light: UIColor(red: 0xD9 / 255, green: 0x77 / 255, blue: 0x06 / 255, alpha: 0.14),
        dark: UIColor(red: 0xFF / 255, green: 0xB3 / 255, blue: 0x5C / 255, alpha: 0.16))
    static let warningText = UIColor(
        light: UIColor(red: 0x93 / 255, green: 0x52 / 255, blue: 0x00 / 255, alpha: 1),
        dark: UIColor(red: 0xFF / 255, green: 0xC2 / 255, blue: 0x7A / 255, alpha: 1))
}
