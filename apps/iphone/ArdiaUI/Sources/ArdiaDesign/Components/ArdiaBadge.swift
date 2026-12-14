import SwiftUI

nonisolated public enum BadgeTone: String, CaseIterable, Sendable {
  case neutral
  case accent
  case success
  case destructive

  public var fill: SchemeColor {
    switch self {
    case .neutral: SemanticColor.rest.scheme
    case .accent: SemanticColor.accent.scheme
    case .success: SemanticColor.success.scheme
    case .destructive: SemanticColor.destructive.scheme
    }
  }

  public var ink: SchemeColor {
    self == .neutral ? SemanticColor.text.scheme : SemanticPalette.onAccent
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
