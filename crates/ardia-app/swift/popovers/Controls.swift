import AppKit

func dynamicColor(light: NSColor, dark: NSColor) -> NSColor {
  NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
  }
}

enum Tint {
  static let tonal = dynamicColor(
    light: NSColor.black.withAlphaComponent(0.07), dark: NSColor.white.withAlphaComponent(0.09))
  static let tonalHover = dynamicColor(
    light: NSColor.black.withAlphaComponent(0.12), dark: NSColor.white.withAlphaComponent(0.16))
  static let rule = NSColor.labelColor.withAlphaComponent(0.12)
}

func symbolImage(_ name: String, _ size: CGFloat = 14, _ weight: NSFont.Weight = .regular) -> NSImage? {
  let configuration = NSImage.SymbolConfiguration(pointSize: size, weight: weight)
  return NSImage(systemSymbolName: name, accessibilityDescription: nil)?
    .withSymbolConfiguration(configuration)
}

func makeLabel(
  _ text: String, size: CGFloat = 13, weight: NSFont.Weight = .regular,
  color: NSColor = .labelColor
) -> NSTextField {
  let field = NSTextField(labelWithString: text)
  field.font = .systemFont(ofSize: size, weight: weight)
  field.textColor = color
  field.lineBreakMode = .byTruncatingTail
  field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
  return field
}

final class FilledView: NSView {
  var fill: NSColor
  init(fill: NSColor, radius: CGFloat) {
    self.fill = fill
    super.init(frame: .zero)
    translatesAutoresizingMaskIntoConstraints = false
    wantsLayer = true
    layer?.cornerCurve = .continuous
    layer?.cornerRadius = radius
  }
  required init?(coder: NSCoder) { fatalError() }
  override func viewDidChangeEffectiveAppearance() {
    super.viewDidChangeEffectiveAppearance()
    refill()
  }
  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    refill()
  }
  func refill() {
    effectiveAppearance.performAsCurrentDrawingAppearance {
      layer?.backgroundColor = fill.cgColor
    }
  }
}

final class FlatButton: NSButton {
  enum Role { case tile, more, download, footer }
  let fill: NSColor
  let hoverFill: NSColor
  let pressedFill: NSColor
  let pad: CGFloat
  var onPress: (() -> Void)?
  var onSecondary: (() -> Void)?
  var hovering = false { didSet { refill() } }

  init(
    symbolName: String?, image customImage: NSImage? = nil, title: String = "", tip: String,
    symbolSize: CGFloat = 15, style: PopoverStyle, role: Role = .tile,
    pad: CGFloat = 20
  ) {
    let radius: CGFloat
    switch role {
    case .tile, .more:
      radius = role == .more ? style.compactHeight / 2 : style.controlRadius
      fill = style.tileFill.color
      hoverFill = style.tileHover.color
      pressedFill = style.tilePressed.color
    case .download, .footer:
      radius = role == .footer ? style.footerRadius : style.buttonRadius
      fill = .clear
      hoverFill = role == .footer ? style.rowHover.color : style.buttonHover.color
      pressedFill = style.buttonPressed.color
    }
    self.pad = pad
    super.init(frame: .zero)
    target = self
    action = #selector(fire)
    self.title = title
    isBordered = false
    toolTip = tip
    contentTintColor = customImage == nil ? .labelColor : nil
    font = .systemFont(ofSize: 12, weight: .medium)
    if let customImage {
      image = customImage
      imagePosition = .imageOnly
      imageScaling = .scaleProportionallyDown
    } else if let symbolName {
      image = symbolImage(symbolName, symbolSize, title.isEmpty ? .regular : .semibold)
      imagePosition = title.isEmpty ? .imageOnly : .imageLeading
      imageHugsTitle = true
    }
    wantsLayer = true
    layer?.cornerCurve = .continuous
    layer?.cornerRadius = radius
    translatesAutoresizingMaskIntoConstraints = false
    setAccessibilityLabel(tip)
  }
  required init?(coder: NSCoder) { fatalError() }

  @objc func fire() { onPress?() }

  override var intrinsicContentSize: NSSize {
    let size = super.intrinsicContentSize
    return NSSize(width: size.width + (title.isEmpty ? 0 : pad), height: size.height)
  }
  override var alignmentRectInsets: NSEdgeInsets { NSEdgeInsets() }
  override func hitTest(_ point: NSPoint) -> NSView? {
    super.hitTest(point) == nil ? nil : self
  }
  override func highlight(_ flag: Bool) {
    super.highlight(flag)
    refill()
  }
  override func rightMouseDown(with event: NSEvent) {
    if let onSecondary { onSecondary() } else { super.rightMouseDown(with: event) }
  }
  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    trackingAreas.forEach(removeTrackingArea)
    addTrackingArea(
      NSTrackingArea(
        rect: bounds, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
  }
  override func mouseEntered(with event: NSEvent) { hovering = true }
  override func mouseExited(with event: NSEvent) { hovering = false }
  override func viewDidChangeEffectiveAppearance() {
    super.viewDidChangeEffectiveAppearance()
    refill()
  }
  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    refill()
  }
  func refill() {
    effectiveAppearance.performAsCurrentDrawingAppearance {
      let color = isHighlighted ? pressedFill : (hovering ? hoverFill : fill)
      layer?.backgroundColor = color.cgColor
    }
  }
}

final class ClosureButton: NSButton {
  var onPress: (() -> Void)?
  init(title: String = "", image: NSImage? = nil, tip: String? = nil) {
    super.init(frame: .zero)
    self.title = title
    self.image = image
    toolTip = tip
    target = self
    action = #selector(fire)
    if let tip { setAccessibilityLabel(tip) }
  }
  required init?(coder: NSCoder) { fatalError() }
  @objc func fire() { onPress?() }
}

class HoverRow: NSView {
  let radius: CGFloat
  let highlights: Bool
  let hoverFill: NSColor
  var onClick: (() -> Void)?
  var onSecondary: (() -> Void)?
  var onHover: ((Bool) -> Void)?
  var hovering = false {
    didSet {
      guard oldValue != hovering else { return }
      onHover?(hovering)
      needsDisplay = true
    }
  }

  init(content: NSView, insets: NSEdgeInsets, style: PopoverStyle, highlights: Bool) {
    radius = style.rowRadius
    hoverFill = style.rowHover.color
    self.highlights = highlights
    super.init(frame: .zero)
    translatesAutoresizingMaskIntoConstraints = false
    content.translatesAutoresizingMaskIntoConstraints = false
    addSubview(content)
    NSLayoutConstraint.activate([
      content.leadingAnchor.constraint(equalTo: leadingAnchor, constant: insets.left),
      content.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -insets.right),
      content.topAnchor.constraint(equalTo: topAnchor, constant: insets.top),
      content.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -insets.bottom),
    ])
  }
  required init?(coder: NSCoder) { fatalError() }

  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    trackingAreas.forEach(removeTrackingArea)
    addTrackingArea(
      NSTrackingArea(
        rect: bounds, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
  }
  override func mouseEntered(with event: NSEvent) { hovering = true }
  override func mouseExited(with event: NSEvent) { hovering = false }
  override func mouseUp(with event: NSEvent) {
    guard let onClick, bounds.contains(convert(event.locationInWindow, from: nil)) else { return }
    onClick()
  }
  override func rightMouseDown(with event: NSEvent) {
    if let onSecondary { onSecondary() } else { super.rightMouseDown(with: event) }
  }
  override func draw(_ dirtyRect: NSRect) {
    guard hovering, highlights else { return }
    effectiveAppearance.performAsCurrentDrawingAppearance {
      hoverFill.setFill()
      NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
    }
  }
}

final class RevealHeader: NSStackView {
  var revealed: NSView?
  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    trackingAreas.forEach(removeTrackingArea)
    addTrackingArea(
      NSTrackingArea(
        rect: bounds, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
  }
  override func mouseEntered(with event: NSEvent) { revealed?.animator().alphaValue = 1 }
  override func mouseExited(with event: NSEvent) { revealed?.animator().alphaValue = 0 }
}

func verticalStack(_ views: [NSView], spacing: CGFloat = 0) -> NSStackView {
  let stack = NSStackView(views: views)
  stack.orientation = .vertical
  stack.alignment = .leading
  stack.spacing = spacing
  stack.translatesAutoresizingMaskIntoConstraints = false
  return stack
}

func horizontalStack(_ views: [NSView], spacing: CGFloat = 8) -> NSStackView {
  let stack = NSStackView(views: views)
  stack.orientation = .horizontal
  stack.alignment = .centerY
  stack.spacing = spacing
  stack.translatesAutoresizingMaskIntoConstraints = false
  return stack
}

func fillWidth(_ view: NSView, of stack: NSStackView) {
  view.translatesAutoresizingMaskIntoConstraints = false
  view.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
}

func spacerView() -> NSView {
  let view = NSView()
  view.setContentHuggingPriority(.init(1), for: .horizontal)
  return view
}

func pinned(_ view: NSView, height: CGFloat) -> NSView {
  view.translatesAutoresizingMaskIntoConstraints = false
  view.heightAnchor.constraint(equalToConstant: height).isActive = true
  return view
}

func bleeding(_ view: NSView, by amount: CGFloat) -> NSView {
  let host = NSView()
  host.translatesAutoresizingMaskIntoConstraints = false
  view.translatesAutoresizingMaskIntoConstraints = false
  host.addSubview(view)
  NSLayoutConstraint.activate([
    view.leadingAnchor.constraint(equalTo: host.leadingAnchor, constant: -amount),
    view.trailingAnchor.constraint(equalTo: host.trailingAnchor, constant: amount),
    view.topAnchor.constraint(equalTo: host.topAnchor),
    view.bottomAnchor.constraint(equalTo: host.bottomAnchor),
  ])
  return host
}

func linkButton(_ title: String, press: @escaping () -> Void) -> ClosureButton {
  let button = ClosureButton(title: title)
  button.isBordered = false
  button.font = .systemFont(ofSize: 11, weight: .semibold)
  button.contentTintColor = .controlAccentColor
  button.onPress = press
  return button
}

func ruleView() -> NSView {
  let view = FilledView(fill: Tint.rule, radius: 0)
  view.heightAnchor.constraint(equalToConstant: 1).isActive = true
  return view
}

func decodedImage(_ base64: String?) -> NSImage? {
  guard let base64, let data = Data(base64Encoded: base64) else { return nil }
  return NSImage(data: data)
}

func makeActionTile(
  symbolName: String, tip: String, on: Bool, style: PopoverStyle, press: @escaping () -> Void
) -> NSView {
  let tile = FlatButton(
    symbolName: symbolName, tip: tip, style: style)
  tile.contentTintColor = on ? .controlAccentColor : .labelColor
  tile.setAccessibilityValue(on ? 1 : 0)
  tile.onPress = press
  return tile
}

enum PopoverContent {
  static func heading(_ title: String) -> NSTextField {
    makeLabel(title, size: 13, weight: .semibold)
  }

  static func usesGlass(_ requested: Bool) -> Bool {
    if #available(macOS 26.0, *) {
      return requested && !NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        && !NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
    }
    return false
  }

  static var fillsUnderArrow: Bool {
    if #available(macOS 14.0, *) { return true }
    return false
  }

  static func fill(glass: Bool) -> NSColor {
    usesGlass(glass) || !fillsUnderArrow ? .clear : .windowBackgroundColor
  }

  static func controller(body: NSView, glass: Bool, style: PopoverStyle, bottom: CGFloat? = nil) -> NSViewController {
    let width = style.width
    let inset = style.inset
    let controller = NSViewController()
    let host = FilledView(fill: fill(glass: glass), radius: 0)
    host.translatesAutoresizingMaskIntoConstraints = true
    body.translatesAutoresizingMaskIntoConstraints = false
    host.addSubview(body)
    let content = host.safeAreaLayoutGuide
    let fixedWidth = content.widthAnchor.constraint(equalToConstant: width)
    fixedWidth.priority = .init(999)
    NSLayoutConstraint.activate([
      fixedWidth,
      body.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: inset),
      body.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -inset),
      body.topAnchor.constraint(equalTo: content.topAnchor, constant: inset),
      body.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -(bottom ?? inset)),
    ])
    controller.view = host
    host.layoutSubtreeIfNeeded()
    let size = NSSize(width: width, height: ceil(host.fittingSize.height))
    host.setFrameSize(size)
    controller.preferredContentSize = size
    return controller
  }
}
