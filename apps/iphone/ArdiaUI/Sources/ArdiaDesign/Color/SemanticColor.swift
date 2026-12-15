import SwiftUI

nonisolated public enum SemanticColor: String, CaseIterable, Sendable {
  case text
  case supporting
  case icon
  case panel
  case field
  case border
  case rest
  case hover
  case pressed
  case accent
  case success
  case destructive

  public var scheme: SchemeColor {
    switch self {
    case .text: SemanticPalette.text
    case .supporting: ColorRoles.subtitleInk
    case .icon: ColorRoles.rowIconInk
    case .panel: ColorRoles.cardSurface
    case .field: SemanticPalette.field
    case .border: SemanticPalette.border
    case .rest: SemanticPalette.rest
    case .hover: SemanticPalette.hover
    case .pressed: SemanticPalette.pressed
    case .accent: ColorRoles.formAccent
    case .success: SemanticPalette.success
    case .destructive: ColorRoles.notSecure
    }
  }

  public var color: Color { scheme.color }

  public var title: String {
    switch self {
    case .text: String(localized: "Text")
    case .supporting: String(localized: "Supporting")
    case .icon: String(localized: "Icon")
    case .panel: String(localized: "Panel")
    case .field: String(localized: "Field")
    case .border: String(localized: "Border")
    case .rest: String(localized: "Rest")
    case .hover: String(localized: "Hover")
    case .pressed: String(localized: "Pressed")
    case .accent: String(localized: "Accent")
    case .success: String(localized: "Success")
    case .destructive: String(localized: "Destructive")
    }
  }
}

nonisolated public enum SemanticPalette {
  public static let text = SchemeColor(light: RGBA(.black), dark: RGBA(.white))
  public static let onAccent = SchemeColor(RGBA(.white))
  public static let field = SchemeColor(light: RGBA(red: 118, green: 118, blue: 128, alpha: 0.12), dark: RGBA(red: 118, green: 118, blue: 128, alpha: 0.24))
  public static let border = SchemeColor(light: RGBA(red: 60, green: 60, blue: 67, alpha: 0.29), dark: RGBA(red: 84, green: 84, blue: 88, alpha: 0.6))
  public static let rest = SchemeColor(light: RGBA(red: 120, green: 120, blue: 128, alpha: 0.16), dark: RGBA(red: 120, green: 120, blue: 128, alpha: 0.32))
  public static let hover = SchemeColor(light: RGBA(red: 120, green: 120, blue: 128, alpha: 0.2), dark: RGBA(red: 120, green: 120, blue: 128, alpha: 0.36))
  public static let pressed = SchemeColor(light: RGBA(red: 120, green: 120, blue: 128, alpha: 0.28), dark: RGBA(red: 120, green: 120, blue: 128, alpha: 0.44))
  public static let success = SchemeColor(light: RGBA(hex: 0x248A3D), dark: RGBA(hex: 0x30D158))
}

nonisolated public enum ContrastFloor: Double, Sendable {
  case text = 4.5
  case largeText = 3

  public var title: String {
    switch self {
    case .text: String(localized: "AA text")
    case .largeText: String(localized: "AA large")
    }
  }
}

nonisolated public enum ContrastCheck {
  public static func ratio(ink: RGBA, on fill: RGBA, over canvas: RGB) -> Double {
    let base = fill.composited(over: canvas)
    return ink.composited(over: base).contrast(with: base)
  }

  public static func ratio(ink: SchemeColor, on fill: SchemeColor, over canvas: SchemeColor, scheme: ColorScheme) -> Double {
    let backdrop = canvas.resolved(for: scheme).composited(over: scheme == .dark ? .black : .white)
    return ratio(ink: ink.resolved(for: scheme), on: fill.resolved(for: scheme), over: backdrop)
  }
}

nonisolated public struct SemanticPair: Hashable, Sendable, Identifiable {
  public let id: String
  public let title: String
  public let sample: String
  public let ink: SchemeColor
  public let fill: SchemeColor
  public let floor: ContrastFloor

  public func ratio(scheme: ColorScheme) -> Double {
    ContrastCheck.ratio(ink: ink, on: fill, over: SemanticColor.panel.scheme, scheme: scheme)
  }

  public func passes(scheme: ColorScheme) -> Bool {
    ratio(scheme: scheme) >= floor.rawValue
  }

  public static let all: [SemanticPair] = [
    SemanticPair(id: "primaryText", title: String(localized: "Primary text"), sample: String(localized: "Page title"), ink: SemanticColor.text.scheme, fill: SemanticColor.panel.scheme, floor: .text),
    SemanticPair(id: "secondaryText", title: String(localized: "Secondary text"), sample: String(localized: "Last updated"), ink: SemanticColor.supporting.scheme, fill: SemanticColor.panel.scheme, floor: .text),
    SemanticPair(id: "fieldText", title: String(localized: "Field text"), sample: String(localized: "Reading list"), ink: SemanticColor.text.scheme, fill: SemanticColor.field.scheme, floor: .text),
    SemanticPair(id: "icon", title: String(localized: "Icon"), sample: String(localized: "History"), ink: SemanticColor.icon.scheme, fill: SemanticColor.panel.scheme, floor: .largeText),
    SemanticPair(id: "primaryAction", title: String(localized: "Primary action"), sample: String(localized: "Continue"), ink: SemanticPalette.onAccent, fill: SemanticColor.accent.scheme, floor: .largeText),
    SemanticPair(id: "destructiveAction", title: String(localized: "Destructive action"), sample: String(localized: "Delete"), ink: SemanticPalette.onAccent, fill: SemanticColor.destructive.scheme, floor: .largeText),
    SemanticPair(id: "link", title: String(localized: "Link"), sample: String(localized: "View details"), ink: SemanticColor.accent.scheme, fill: SemanticColor.panel.scheme, floor: .largeText),
    SemanticPair(id: "neutralBadge", title: String(localized: "Neutral badge"), sample: BadgeTone.neutral.title, ink: BadgeTone.neutral.ink, fill: BadgeTone.neutral.fill, floor: .text),
    SemanticPair(id: "accentBadge", title: String(localized: "Accent badge"), sample: BadgeTone.accent.title, ink: BadgeTone.accent.ink, fill: BadgeTone.accent.fill, floor: .text),
    SemanticPair(id: "successBadge", title: String(localized: "Success badge"), sample: BadgeTone.success.title, ink: BadgeTone.success.ink, fill: BadgeTone.success.fill, floor: .text),
    SemanticPair(id: "destructiveBadge", title: String(localized: "Destructive badge"), sample: BadgeTone.destructive.title, ink: BadgeTone.destructive.ink, fill: BadgeTone.destructive.fill, floor: .text),
  ]
}
