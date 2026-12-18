import SwiftUI

public enum PressKind: String, CaseIterable, Sendable {
  case glyphOnGlass
  case filled
  case row

  public struct Visual: Equatable, Sendable {
    public let opacity: Double
    public let scale: CGFloat
    public let highlightsRow: Bool

    static let rest = Visual(opacity: 1, scale: 1, highlightsRow: false)
  }

  public func visual(pressed: Bool, reduceMotion: Bool) -> Visual {
    guard pressed else { return .rest }
    let visual: Visual =
      switch self {
      case .glyphOnGlass: Visual(opacity: 1, scale: 0.94, highlightsRow: false)
      case .filled: Visual(opacity: 1, scale: 0.97, highlightsRow: false)
      case .row: Visual(opacity: 1, scale: 1, highlightsRow: true)
      }
    guard reduceMotion, visual.scale != 1 else { return visual }
    return Visual(opacity: min(visual.opacity, 0.7), scale: 1, highlightsRow: visual.highlightsRow)
  }
}

public struct ArdiaPressStyle: ButtonStyle {
  let kind: PressKind
  let highlighted: Bool

  public init(_ kind: PressKind, highlighted: Bool = false) {
    self.kind = kind
    self.highlighted = highlighted
  }

  public func makeBody(configuration: Configuration) -> some View {
    configuration.label.loadingLabel().pressEffect(kind, isPressed: configuration.isPressed, highlighted: highlighted)
  }
}

extension View {
  public func pressEffect(_ kind: PressKind, isPressed: Bool, highlighted: Bool = false) -> some View {
    modifier(PressEffect(kind: kind, isPressed: isPressed, highlighted: highlighted))
  }
}

private struct PressEffect: ViewModifier {
  let kind: PressKind
  let isPressed: Bool
  let highlighted: Bool

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.isEnabled) private var isEnabled
  @State private var holding = false
  @State private var generation = 0

  func body(content: Content) -> some View {
    let pressed = isEnabled && (isPressed || holding)
    let visual = kind.visual(pressed: pressed, reduceMotion: reduceMotion)
    let curve = pressed ? Motion.press.animation : Motion.pressRelease.animation
    content
      .animation(curve) { view in
        view
          .opacity(visual.opacity)
          .scaleEffect(visual.scale)
      }
      .background {
        if kind == .row {
          ContainerRelativeShape()
            .fill(.fill.tertiary)
            .opacity(visual.highlightsRow || highlighted ? 1 : 0)
            .animation(curve, value: visual.highlightsRow)
        }
      }
      .contentShape(.rect)
      .onChange(of: isPressed) { _, pressed in
        guard pressed else { return }
        generation += 1
        hold(generation)
      }
  }

  private func hold(_ press: Int) {
    holding = true
    Task {
      try? await Task.sleep(for: Motion.pressMinimumHold)
      guard press == generation else { return }
      holding = false
    }
  }
}

extension ButtonStyle where Self == ArdiaPressStyle {
  public static var ardiaGlyphOnGlass: ArdiaPressStyle { ArdiaPressStyle(.glyphOnGlass) }
  public static var ardiaFilled: ArdiaPressStyle { ArdiaPressStyle(.filled) }
  public static var ardiaRow: ArdiaPressStyle { ArdiaPressStyle(.row) }
}

#Preview("Glyph on Glass") {
  Button("New Tab", systemImage: "plus") {}
    .labelStyle(.iconOnly)
    .font(.system(size: 18, weight: .medium))
    .frame(width: BarInsets.control, height: BarInsets.control)
    .buttonStyle(.ardiaGlyphOnGlass)
    .clarityGlass(.regular.interactive(), in: .circle)
    .padding()
    .background(SpaceGradient(look: .defaultLook, incognito: false, dark: false))
}

#Preview("Filled") {
  Button {} label: {
    Text("Continue")
      .font(.body.weight(.semibold))
      .foregroundStyle(.white)
      .frame(maxWidth: .infinity, minHeight: 50)
      .background(ColorRoles.formAccent.color, in: .rect(cornerRadius: Radius.control, style: .continuous))
  }
  .buttonStyle(.ardiaFilled)
  .padding()
}

#Preview("Row") {
  VStack(spacing: 0) {
    Button {} label: {
      Label("History", systemImage: "clock")
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .padding(.horizontal, Spacing.page)
    }
    .buttonStyle(.ardiaRow)
    Divider()
    Button {} label: {
      Label("Bookmarks", systemImage: "book")
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .padding(.horizontal, Spacing.page)
    }
    .buttonStyle(.ardiaRow)
  }
  .tint(.primary)
}
