import ArdiaDesign
import SwiftUI

nonisolated enum SearchFieldCopy {
  static let placeholder = "Search…"
  static let label = "Search or Enter Address"
}

nonisolated enum SearchFieldEdit {
  case typed
  case deleted
  case pasted
}

struct SearchFieldActions {
  var change: (String, SearchFieldEdit) -> Void
  var submit: () -> Void
  var escape: () -> Void
  var arrow: (Bool) -> Void
  var accept: () -> Bool = { false }
  var dismissCompletion: () -> Bool = { false }
  var acceptScope: () -> Bool = { false }
  var leaveScope: () -> Bool = { false }
}

#if canImport(UIKit)
import UIKit

struct SearchTextField: UIViewRepresentable {
  let text: String
  let completion: String
  let wantsFocus: Bool
  let selectsAllOnFocus: Bool
  let selectAllToken: Int
  let fontSize: CGFloat
  let incognito: Bool
  let accent: Color
  var placeholder = SearchFieldCopy.placeholder
  var offersScope = false
  let actions: SearchFieldActions

  func makeCoordinator() -> Coordinator { Coordinator(actions: actions) }

  func makeUIView(context: Context) -> CompletingTextField {
    let field = CompletingTextField()
    field.delegate = context.coordinator
    field.keyboardType = .webSearch
    field.returnKeyType = .go
    field.enablesReturnKeyAutomatically = true
    field.autocapitalizationType = .none
    field.autocorrectionType = .no
    field.spellCheckingType = .no
    field.smartQuotesType = .no
    field.smartDashesType = .no
    field.smartInsertDeleteType = .no
    field.textContentType = .URL
    field.clearButtonMode = .never
    field.adjustsFontForContentSizeCategory = false
    field.accessibilityLabel = SearchFieldCopy.label
    field.setContentHuggingPriority(.defaultLow, for: .horizontal)
    field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    field.addTarget(context.coordinator, action: #selector(Coordinator.editingChanged(_:)), for: .editingChanged)
    field.text = text
    context.coordinator.typed = text
    return field
  }

  func updateUIView(_ field: CompletingTextField, context: Context) {
    let coordinator = context.coordinator
    coordinator.actions = actions
    coordinator.selectsAllOnFocus = selectsAllOnFocus
    field.onEscape = actions.escape
    field.onArrow = actions.arrow
    field.onAccept = actions.accept
    field.onDismissCompletion = actions.dismissCompletion
    field.onAcceptScope = actions.acceptScope
    field.onLeaveScope = actions.leaveScope
    field.offersScope = offersScope
    let font = UIFont.systemFont(ofSize: fontSize, weight: .medium)
    if field.font != font || field.attributedPlaceholder?.string != placeholder {
      field.font = font
      field.attributedPlaceholder = NSAttributedString(
        string: placeholder,
        attributes: [.foregroundColor: UIColor(SemanticColor.supporting.color), .font: font]
      )
    }
    field.keyboardAppearance = incognito ? .dark : .default
    field.tintColor = UIColor(accent)
    field.completionTint = UIColor(accent)
    field.textColor = UIColor(SearchInk.color(SearchInk.primary, scheme: context.environment.colorScheme, incognito: incognito))
    field.wantsFocus = wantsFocus
    guard field.markedTextRange == nil else { return }
    if text != coordinator.typed {
      coordinator.typed = text
      field.text = text
    }
    if selectAllToken != coordinator.selectAllToken {
      coordinator.selectAllToken = selectAllToken
      Task { @MainActor in field.selectAll(nil) }
    }
    field.completion = completion
    if wantsFocus, !field.isFirstResponder {
      Task { @MainActor in
        if field.wantsFocus, field.window != nil, !field.isFirstResponder { field.becomeFirstResponder() }
      }
    } else if !wantsFocus, field.isFirstResponder {
      field.resignFirstResponder()
    }
  }

  final class Coordinator: NSObject, UITextFieldDelegate {
    var actions: SearchFieldActions
    var typed = ""
    var selectsAllOnFocus = false
    var selectAllToken = 0
    private var selectedAllOnce = false

    init(actions: SearchFieldActions) {
      self.actions = actions
    }

    @objc func editingChanged(_ field: UITextField) {
      let next = field.text ?? ""
      let deletion = next.count <= typed.count && typed.hasPrefix(next)
      typed = next
      let pasting = (field as? CompletingTextField)?.isPasting == true
      actions.change(next, deletion || field.markedTextRange != nil ? .deleted : pasting ? .pasted : .typed)
      field.setNeedsLayout()
    }

    func textFieldDidChangeSelection(_ field: UITextField) {
      field.setNeedsLayout()
    }

    func textFieldDidEndEditing(_ field: UITextField) {
      field.setNeedsLayout()
    }

    func textFieldDidBeginEditing(_ field: UITextField) {
      guard selectsAllOnFocus, !selectedAllOnce, !(field.text ?? "").isEmpty else { return }
      selectedAllOnce = true
      Task { @MainActor in field.selectAll(nil) }
    }

    func textFieldShouldReturn(_ field: UITextField) -> Bool {
      actions.submit()
      return false
    }
  }
}

final class CompletingTextField: UITextField {
  var onEscape: (() -> Void)?
  var onArrow: ((Bool) -> Void)?
  var onAccept: (() -> Bool)?
  var onDismissCompletion: (() -> Bool)?
  var onAcceptScope: (() -> Bool)?
  var onLeaveScope: (() -> Bool)?
  var offersScope = false
  var wantsFocus = false
  private(set) var isPasting = false
  var completionTint: UIColor = .tintColor {
    didSet { if completionTint != oldValue { styleCompletion() } }
  }
  var completion = "" {
    didSet {
      guard completion != oldValue else { return }
      styleCompletion()
      setNeedsLayout()
      if oldValue.isEmpty, !completion.isEmpty, UIAccessibility.isVoiceOverRunning, isFirstResponder {
        UIAccessibility.post(notification: .announcement, argument: text.map { $0 + completion })
      }
    }
  }
  private let completionLabel = UILabel()

  private var showsCompletion: Bool {
    !completion.isEmpty && isFirstResponder && markedTextRange == nil && caretIsAtEnd
  }

  private var caretIsAtEnd: Bool {
    guard let range = selectedTextRange, range.isEmpty else { return false }
    return compare(range.end, to: endOfDocument) == .orderedSame
  }

  override init(frame: CGRect) {
    super.init(frame: frame)
    completionLabel.isAccessibilityElement = false
    completionLabel.layer.cornerRadius = 4
    completionLabel.layer.masksToBounds = true
    completionLabel.isUserInteractionEnabled = false
    addSubview(completionLabel)
  }

  required init?(coder: NSCoder) { nil }

  static let horizontalInset: CGFloat = 3

  override func textRect(forBounds bounds: CGRect) -> CGRect {
    super.textRect(forBounds: bounds).insetBy(dx: Self.horizontalInset, dy: 0)
  }

  override func editingRect(forBounds bounds: CGRect) -> CGRect {
    super.editingRect(forBounds: bounds).insetBy(dx: Self.horizontalInset, dy: 0)
  }

  override func placeholderRect(forBounds bounds: CGRect) -> CGRect {
    super.placeholderRect(forBounds: bounds).insetBy(dx: Self.horizontalInset, dy: 0)
  }

  override var accessibilityValue: String? {
    get { InlineCompletion.spoken(typed: text ?? "", completion: showsCompletion ? completion : "") }
    set {}
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    guard showsCompletion else {
      completionLabel.isHidden = true
      return
    }
    styleCompletion()
    let caret = textInputView.convert(caretRect(for: endOfDocument), to: self)
    let lane = editingRect(forBounds: bounds)
    let size = completionLabel.intrinsicContentSize
    let x = caret.minX + 1
    completionLabel.frame = CGRect(x: x, y: lane.midY - size.height / 2, width: min(size.width, max(0, lane.maxX - x)), height: size.height)
    completionLabel.isHidden = false
    bringSubviewToFront(completionLabel)
  }

  private func styleCompletion() {
    completionLabel.font = font
    completionLabel.textColor = .label
    completionLabel.backgroundColor = completionTint.withAlphaComponent(0.28)
    completionLabel.lineBreakMode = .byClipping
    completionLabel.text = completion
  }

  override func deleteBackward() {
    if (text ?? "").isEmpty, markedTextRange == nil, onLeaveScope?() == true { return }
    if showsCompletion, onDismissCompletion?() == true { return }
    super.deleteBackward()
  }

  override func paste(_ sender: Any?) {
    _ = onDismissCompletion?()
    isPasting = true
    defer { isPasting = false }
    super.paste(sender)
  }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    if wantsFocus, window != nil, !isFirstResponder { becomeFirstResponder() }
  }

  override var keyCommands: [UIKeyCommand]? {
    let base = [
      UIKeyCommand(input: UIKeyCommand.inputEscape, modifierFlags: [], action: #selector(escapePressed)),
      UIKeyCommand(input: UIKeyCommand.inputUpArrow, modifierFlags: [], action: #selector(upPressed)),
      UIKeyCommand(input: UIKeyCommand.inputDownArrow, modifierFlags: [], action: #selector(downPressed)),
      UIKeyCommand(title: "Select Address", action: #selector(selectAddress), input: "l", modifierFlags: .command),
    ]
    let accepting = showsCompletion ? [
      UIKeyCommand(input: UIKeyCommand.inputRightArrow, modifierFlags: [], action: #selector(acceptPressed)),
      UIKeyCommand(input: UIKeyCommand.inputEnd, modifierFlags: [], action: #selector(acceptPressed)),
    ] : []
    let tabbing = offersScope || showsCompletion ? [UIKeyCommand(input: "\t", modifierFlags: [], action: #selector(tabPressed))] : []
    let commands = base + accepting + tabbing
    for command in commands { command.wantsPriorityOverSystemBehavior = true }
    return commands
  }

  @objc private func escapePressed() {
    if showsCompletion, onDismissCompletion?() == true { return }
    onEscape?()
  }
  @objc private func acceptPressed() { _ = onAccept?() }
  @objc private func tabPressed() {
    if offersScope, onAcceptScope?() == true { return }
    if showsCompletion { _ = onAccept?() }
  }
  @objc private func upPressed() { onArrow?(true) }
  @objc private func downPressed() { onArrow?(false) }
  @objc private func selectAddress() { selectAll(nil) }
}
#else
struct SearchTextField: View {
  let text: String
  let completion: String
  let wantsFocus: Bool
  let selectsAllOnFocus: Bool
  let selectAllToken: Int
  let fontSize: CGFloat
  let incognito: Bool
  let accent: Color
  var placeholder = SearchFieldCopy.placeholder
  var offersScope = false
  let actions: SearchFieldActions

  var body: some View {
    TextField(placeholder, text: Binding(get: { text }, set: { actions.change($0, $0.count < text.count ? .deleted : .typed) }))
      .font(.system(size: fontSize, weight: .medium))
      .textFieldStyle(.plain)
      .onSubmit(actions.submit)
      .accessibilityLabel(SearchFieldCopy.label)
  }
}
#endif
