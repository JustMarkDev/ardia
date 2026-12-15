import SwiftUI

nonisolated public enum ButtonKind: String, CaseIterable, Sendable {
  case primary
  case secondary
  case destructive
  case borderless

  public var ink: SchemeColor {
    switch self {
    case .primary, .destructive: SemanticPalette.onAccent
    case .secondary: SemanticColor.text.scheme
    case .borderless: SemanticColor.accent.scheme
    }
  }

  public var fill: SchemeColor? {
    switch self {
    case .primary: SemanticColor.accent.scheme
    case .secondary: SemanticColor.rest.scheme
    case .destructive: SemanticColor.destructive.scheme
    case .borderless: nil
    }
  }

  public var pressedOverlay: SchemeColor {
    switch self {
    case .primary, .destructive: SchemeColor(RGBA(.black, alpha: 0.16))
    case .secondary, .borderless: SemanticColor.pressed.scheme
    }
  }

  public var title: String {
    switch self {
    case .primary: String(localized: "Primary")
    case .secondary: String(localized: "Secondary")
    case .destructive: String(localized: "Destructive")
    case .borderless: String(localized: "Borderless")
    }
  }
}

public struct ArdiaButtonStyle: ButtonStyle {
  let kind: ButtonKind
  let fullWidth: Bool

  public init(_ kind: ButtonKind, fullWidth: Bool = false) {
    self.kind = kind
    self.fullWidth = fullWidth
  }

  public func makeBody(configuration: Configuration) -> some View {
    ArdiaButtonBody(kind: kind, fullWidth: fullWidth, configuration: configuration)
  }
}

private struct ArdiaButtonBody: View {
  let kind: ButtonKind
  let fullWidth: Bool
  let configuration: ButtonStyleConfiguration

  @Environment(\.isEnabled) private var isEnabled
  @Environment(\.isButtonLoading) private var isLoading
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let presentation = LoadingPresentation(isLoading: isLoading, reduceMotion: reduceMotion)
    let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
    configuration.label
      .textRole(.label)
      .lineLimit(1)
      .foregroundStyle(kind.ink.style)
      .loadingConcealed(presentation)
      .overlay {
        LoadingIndicator(presentation.indicator, tint: kind.ink.color)
          .accessibilityHidden(true)
      }
      .padding(.horizontal, fullWidth ? Spacing.tight : Spacing.medium)
      .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: HitTarget.minimum)
      .background {
        if let fill = kind.fill {
          shape.fill(fill.style)
        }
      }
      .overlay {
        shape
          .fill(kind.pressedOverlay.style)
          .opacity(configuration.isPressed && !isLoading ? 1 : 0)
          .allowsHitTesting(false)
      }
      .contentShape(shape)
      .opacity(presentation.chromeOpacity(isEnabled: isEnabled))
      .pressEffect(.filled, isPressed: configuration.isPressed)
  }
}

extension ButtonStyle where Self == ArdiaButtonStyle {
  public static func ardia(_ kind: ButtonKind, fullWidth: Bool = false) -> ArdiaButtonStyle {
    ArdiaButtonStyle(kind, fullWidth: fullWidth)
  }
}

#Preview("Buttons") {
  VStack(spacing: Spacing.small) {
    ForEach(ButtonKind.allCases, id: \.self) { kind in
      HStack(spacing: Spacing.small) {
        Button(kind.title) {}.buttonStyle(.ardia(kind))
        Button(kind.title) {}.buttonStyle(.ardia(kind)).disabled(true)
        Button(kind.title) {}.buttonStyle(.ardia(kind)).loading(true)
      }
    }
  }
  .padding()
}
