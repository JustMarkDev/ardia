import SwiftUI

nonisolated public struct GlassClarity: Hashable, Sendable {
  public static let standard = GlassClarity(0.5)
  public static let frosted = GlassClarity(0)
  public static let clear = GlassClarity(1)
  public static let accessibilityStep = 0.1
  static let steps = 100.0
  static let frostedVeil = 0.42
  static let clearSideVeil = 0.16

  public let value: Double

  public init(_ value: Double) {
    guard value.isFinite else {
      self.value = 0.5
      return
    }
    self.value = (min(max(value, 0), 1) * Self.steps).rounded() / Self.steps
  }

  public var isStandard: Bool { self == .standard }

  public func title(locale: Locale = .autoupdatingCurrent) -> String {
    switch self {
    case .frosted: String(localized: "Frosted")
    case .clear: String(localized: "Clear")
    case .standard: String(localized: "Standard")
    default: value.formatted(.percent.precision(.fractionLength(0)).locale(locale))
    }
  }

  public func stepped(_ increment: Bool) -> GlassClarity {
    GlassClarity(value + (increment ? Self.accessibilityStep : -Self.accessibilityStep))
  }

  public var glass: Glass {
    value > Self.standard.value ? .clear : .regular
  }

  public var veil: Double {
    let standard = Self.standard.value
    if value < standard { return (standard - value) / standard * Self.frostedVeil }
    if value > standard { return (1 - value) / standard * Self.clearSideVeil }
    return 0
  }

  func shadeOpacity(dark: Bool, reduceTransparency: Bool) -> Double {
    guard !reduceTransparency else { return 0 }
    let strength = 1 - abs(value - Self.standard.value) / Self.standard.value
    return (dark ? 0.28 : 0.08) * strength
  }

  public func veilColor(dark: Bool) -> Color {
    (dark ? Color.black : Color.white).opacity(veil)
  }

  public func chrome(reduceTransparency: Bool) -> GlassClarity {
    reduceTransparency ? .standard : self
  }
}

extension EnvironmentValues {
  @Entry public var glassClarity: GlassClarity = .standard
}

public enum GlassTokens {
  public static let barMergeSpacing: CGFloat = 12
  public static let deckHeaderSpacing: CGFloat = 8
  public static let incognitoClearTint = RGBA(red: 28, green: 29, blue: 34, alpha: 0.719)
  public static let searchFieldTint = SchemeColor(light: RGBA(.black, alpha: 0.06), dark: RGBA(.white, alpha: 0.10))
  public static let searchPanelTint = Color.black.opacity(0.14)
  public static let searchPanelCloud = SchemeColor(light: RGBA(.white, alpha: 0.44), dark: RGBA(.black, alpha: 0.34))
  public static let searchBackdropShade = Color.black.opacity(0.16)

  public static func glass(
    clarity: GlassClarity = .standard,
    interactive: Bool,
    tint: RGBA?,
    incognito: Bool
  ) -> Glass {
    var glass = clarity.glass
    if incognito, clarity.value > GlassClarity.standard.value {
      glass = glass.tint(incognitoClearTint.color)
    } else if let tint, !incognito {
      glass = glass.tint(tint.color)
    }
    return glass.interactive(interactive)
  }
}

private struct ChromeGlassClarity: ViewModifier {
  let stored: Double
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

  func body(content: Content) -> some View {
    content.environment(\.glassClarity, GlassClarity(stored).chrome(reduceTransparency: reduceTransparency))
  }
}

private struct ClarityVeil<S: Shape>: ViewModifier {
  let clarity: GlassClarity
  let isShown: Bool
  let shape: S
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

  func body(content: Content) -> some View {
    let dark = scheme == .dark
    let shade = clarity.shadeOpacity(dark: dark, reduceTransparency: reduceTransparency)
    content.background {
      shape
        .fill(clarity.veilColor(dark: dark))
        .background(Color.black.opacity(shade), in: shape)
        .opacity(isShown ? 1 : 0)
        .allowsHitTesting(false)
    }
  }
}

private struct MaterializedGlass<S: Shape>: ViewModifier {
  let isShown: Bool
  let handedOff: Bool
  let glass: Glass
  let clarity: GlassClarity
  let shape: S

  func body(content: Content) -> some View {
    content
      .modifier(ClarityVeil(clarity: clarity, isShown: isShown && !handedOff, shape: shape))
      .glassEffect(isShown && !handedOff ? glass : .identity, in: shape)
      .transaction(value: handedOff) { $0.animation = nil }
      .animation(Motion.glassMaterialize, value: isShown)
  }
}

private struct HandedOff: ViewModifier {
  let handedOff: Bool

  func body(content: Content) -> some View {
    content
      .opacity(handedOff ? 0 : 1)
      .transaction(value: handedOff) { $0.animation = nil }
  }
}

private struct IncognitoGlassScheme: ViewModifier {
  let incognito: Bool
  @Environment(\.colorScheme) private var scheme

  func body(content: Content) -> some View {
    content.environment(\.colorScheme, incognito ? .dark : scheme)
  }
}

extension View {
  public func materializedGlass(
    _ isShown: Bool,
    _ glass: Glass = .regular,
    in shape: some Shape,
    handedOff: Bool = false,
    clarity: GlassClarity = .standard
  ) -> some View {
    modifier(MaterializedGlass(isShown: isShown, handedOff: handedOff, glass: glass, clarity: clarity, shape: shape))
  }

  public func clarityGlass(_ glass: Glass, clarity: GlassClarity = .standard, in shape: some Shape) -> some View {
    modifier(ClarityVeil(clarity: clarity, isShown: true, shape: shape))
      .glassEffect(glass, in: shape)
  }

  public func chromeGlassClarity(_ stored: Double) -> some View {
    modifier(ChromeGlassClarity(stored: stored))
  }

  public func handedOff(_ handedOff: Bool) -> some View {
    modifier(HandedOff(handedOff: handedOff))
  }

  public func incognitoGlassScheme(_ incognito: Bool) -> some View {
    modifier(IncognitoGlassScheme(incognito: incognito))
  }

  public func roundMenuPreview() -> some View {
    #if os(iOS)
    contentShape(.contextMenuPreview, Circle())
    #else
    self
    #endif
  }
}

#Preview("Glass Controls") {
  @Previewable @State var shown = true
  ZStack {
    SpaceGradient(look: SpaceLook(preset: .blue), incognito: false, dark: false)
    VStack(spacing: Spacing.large) {
      GlassEffectContainer(spacing: GlassTokens.barMergeSpacing) {
        HStack(spacing: GlassTokens.barMergeSpacing) {
          Image(systemName: "square.on.square")
            .frame(width: BarInsets.control, height: BarInsets.control)
            .materializedGlass(shown, GlassTokens.glass(interactive: true, tint: nil, incognito: false), in: .circle)
          Image(systemName: "plus")
            .frame(maxWidth: .infinity, minHeight: BarInsets.control)
            .materializedGlass(shown, GlassTokens.glass(interactive: true, tint: SpaceInk.glassTint(for: SpaceLook(preset: .blue), incognito: false), incognito: false), in: .capsule)
          Image(systemName: "gearshape")
            .frame(width: BarInsets.control, height: BarInsets.control)
            .materializedGlass(shown, GlassTokens.glass(interactive: true, tint: nil, incognito: false), in: .circle)
        }
      }
      .padding(.horizontal, 38)
      Button(shown ? "Dematerialize" : "Materialize") { shown.toggle() }
        .buttonStyle(.glass)
    }
  }
}
