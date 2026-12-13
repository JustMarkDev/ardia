import Foundation

nonisolated public enum SpacePreset: String, CaseIterable, Sendable, Codable {
  case plum, blue, purple, pink, red, orange, yellow, green, neutral

  public var name: String {
    switch self {
    case .plum: "Plum"
    case .blue: "Blue"
    case .purple: "Purple"
    case .pink: "Pink"
    case .red: "Red"
    case .orange: "Orange"
    case .yellow: "Yellow"
    case .green: "Green"
    case .neutral: "Neutral"
    }
  }

  public var swatch: RGB {
    switch self {
    case .plum: RGB(hex: 0xC07A98)
    case .blue: RGB(hex: 0x4691C3)
    case .purple: RGB(hex: 0x7873AF)
    case .pink: RGB(hex: 0xD37B8B)
    case .red: RGB(hex: 0xC1575C)
    case .orange: RGB(hex: 0xD87249)
    case .yellow: RGB(hex: 0xE3AC38)
    case .green: RGB(hex: 0x3EB489)
    case .neutral: RGB(hex: 0x8E8E93)
    }
  }

  public var fixedTint: RGB? {
    self == .plum ? RGB(hex: 0xB25B6B) : nil
  }
}

nonisolated public struct SpaceLook: Hashable, Sendable {
  public let preset: SpacePreset?
  public let swatch: RGB
  public let tint: RGB
  public let isNeutral: Bool
  public let lightTheme: ThemeDrawing?
  public let darkTheme: ThemeDrawing?
  public let themeJSON: String?

  static let hueSaturation = 0.36
  static let hueLightness = 0.527
  static let neutralSaturation = 0.12

  public init(preset: SpacePreset) {
    let neutral = preset == .neutral
    self.preset = preset
    swatch = preset.swatch
    tint = preset.fixedTint ?? Self.tint(forHueOf: preset.swatch, grey: neutral)
    isNeutral = neutral
    lightTheme = nil
    darkTheme = nil
    themeJSON = nil
  }

  public init(custom color: RGB) {
    self.init(custom: color, light: nil, dark: nil, json: nil)
  }

  public init(custom color: RGB, light: ThemeDrawing?, dark: ThemeDrawing?, json: String?, preset: SpacePreset? = nil) {
    let accent = color.clamped.snapped
    let neutral = HSL(accent).saturation < Self.neutralSaturation
    self.preset = preset
    swatch = accent
    tint = Self.tint(forHueOf: accent, grey: neutral)
    isNeutral = neutral
    lightTheme = light
    darkTheme = dark
    themeJSON = json
  }

  public func theme(dark: Bool) -> ThemeDrawing? {
    dark ? darkTheme : lightTheme
  }

  public static let defaultLook = SpaceLook(preset: .plum)

  static func tint(forHueOf swatch: RGB, grey: Bool) -> RGB {
    HSL(hue: HSL(swatch).hue, saturation: grey ? 0 : hueSaturation, lightness: hueLightness).rgb.snapped
  }
}
