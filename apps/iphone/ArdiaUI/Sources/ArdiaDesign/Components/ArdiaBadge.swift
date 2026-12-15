import SwiftUI

nonisolated public enum BadgeTone: String, CaseIterable, Sendable {
  case neutral
  case accent
  case success
  case destructive

  public var fill: SchemeColor {
    switch self {
    case .neutral: SemanticColor.rest.scheme
    case .accent:
      SchemeColor(
        light: RGBA(ColorRoles.formAccent.light.rgb, alpha: 0.14),
        dark: RGBA(ColorRoles.formAccent.dark.rgb, alpha: 0.22)
      )
    case .success:
      SchemeColor(
        light: RGBA(SemanticPalette.success.light.rgb, alpha: 0.14),
        dark: RGBA(SemanticPalette.success.dark.rgb, alpha: 0.22)
      )
    case .destructive:
      SchemeColor(
        light: RGBA(ColorRoles.notSecure.light.rgb, alpha: 0.14),
        dark: RGBA(ColorRoles.notSecure.dark.rgb, alpha: 0.22)
      )
    }
  }

  public var ink: SchemeColor {
    switch self {
    case .neutral: SemanticColor.text.scheme
    case .accent: SchemeColor(light: RGBA(hex: 0x0055CC), dark: RGBA(hex: 0x64B5FF))
    case .success: SchemeColor(light: RGBA(hex: 0x146C2E), dark: RGBA(hex: 0x52E076))
    case .destructive: SchemeColor(light: RGBA(hex: 0xBA1C1C), dark: RGBA(hex: 0xFF847E))
    }
  }

  public var title: String {
    switch self {
    case .neutral: String(localized: "Neutral")
    case .accent: String(localized: "Accent")
    case .success: String(localized: "Success")
    case .destructive: String(localized: "Destructive")
    }
  }
}

public struct ArdiaBadge: View {
  let text: String
  let tone: BadgeTone

  public init(_ text: String, tone: BadgeTone = .neutral) {
    self.text = text
    self.tone = tone
  }

  public var body: some View {
    Text(text)
      .textRole(.badge)
      .lineLimit(1)
      .foregroundStyle(tone.ink.style)
      .padding(.horizontal, Spacing.tight)
      .padding(.vertical, Spacing.scale[2])
      .background(tone.fill.style, in: .rect(cornerRadius: Radius.badge, style: .continuous))
  }
}

#Preview("Badges") {
  HStack {
    ForEach(BadgeTone.allCases, id: \.self) { ArdiaBadge($0.title, tone: $0) }
  }
  .padding()
}
