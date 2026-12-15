import AppKit
import SwiftUI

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

final class FlippedView: NSView {
  override var isFlipped: Bool { true }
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
  let fill: NSColor
  let hoverFill: NSColor
  let pad: CGFloat
  var onPress: (() -> Void)?
  var onSecondary: (() -> Void)?
  var hovering = false { didSet { refill() } }

  init(
    symbolName: String?, image customImage: NSImage? = nil, title: String = "", tip: String,
    symbolSize: CGFloat = 15, fill: NSColor, hoverFill: NSColor, radius: CGFloat,
    pad: CGFloat = 20
  ) {
    self.fill = fill
    self.hoverFill = hoverFill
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
      layer?.backgroundColor = (hovering ? hoverFill : fill).cgColor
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

final class HoverRow: NSView {
  let radius: CGFloat
  let highlights: Bool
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

  init(content: NSView, insets: NSEdgeInsets, radius: CGFloat, highlights: Bool) {
    self.radius = radius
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
      Tint.tonalHover.setFill()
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

@available(macOS 26.0, *)
struct GlassTileView: View {
  let symbolName: String
  let tip: String
  let on: Bool
  let press: () -> Void

  var body: some View {
    Button(action: press) {
      Image(systemName: symbolName)
        .font(.system(size: 15))
        .foregroundStyle(on ? Color.accentColor : Color.primary)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
    .buttonStyle(.plain)
    .glassEffect(.regular.interactive(), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    .help(tip)
    .accessibilityLabel(tip)
  }
}

func makeActionTile(
  symbolName: String, tip: String, on: Bool, glass: Bool, press: @escaping () -> Void
) -> NSView {
  if #available(macOS 26.0, *), glass {
    let host = NSHostingView(
      rootView: GlassTileView(symbolName: symbolName, tip: tip, on: on, press: press))
    host.sizingOptions = []
    host.translatesAutoresizingMaskIntoConstraints = false
    return host
  }
  let tile = FlatButton(
    symbolName: symbolName, tip: tip, fill: Tint.tonal, hoverFill: Tint.tonalHover, radius: 10)
  tile.contentTintColor = on ? .controlAccentColor : .labelColor
  tile.onPress = press
  return tile
}
