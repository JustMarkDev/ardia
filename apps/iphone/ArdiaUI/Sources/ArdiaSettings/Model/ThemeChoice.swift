import ArdiaDesign
import Foundation

nonisolated public struct SavedTheme: Hashable, Sendable {
  public var json: String
  public var accent: String
  public var palette: [String]
  public var mode: ThemeMode
  public var texture: ThemeTexture
  public var intensity: Double
  public var translucency: Double
  public var grain: Double
  public var angle: Double
  public var editsDark: Bool?
  public var shownDark: Bool
  public var keptReadable: Bool
  public var stops: [ThemeStop]
  public var drawing: ThemeDrawing?

  public init(
    json: String, accent: String, palette: [String], mode: ThemeMode = .auto,
    texture: ThemeTexture = .grain, intensity: Double = 0.5, translucency: Double = 1, grain: Double = 0, angle: Double = 135, editsDark: Bool? = nil,
    shownDark: Bool = false, keptReadable: Bool = false, stops: [ThemeStop] = [], drawing: ThemeDrawing? = nil
  ) {
    self.json = json
    self.accent = accent
    self.palette = palette
    self.mode = mode
    self.texture = texture
    self.intensity = intensity
    self.translucency = translucency
    self.grain = grain
    self.angle = angle
    self.editsDark = editsDark
    self.shownDark = shownDark
    self.keptReadable = keptReadable
    self.stops = stops
    self.drawing = drawing
  }

  public static func look(_ appDark: (Bool) -> SavedTheme?, preset: SpacePreset? = nil) -> SpaceLook? {
    guard let forLight = appDark(false), let forDark = appDark(true) else { return nil }
    let light = [forLight, forDark].first { !$0.shownDark } ?? forLight
    let dark = [forDark, forLight].first { $0.shownDark } ?? forDark
    return SpaceLook(
      custom: RGB(hexString: forLight.accent) ?? SpacePreset.plum.swatch, light: light.drawing, dark: dark.drawing, json: forLight.json, preset: preset)
  }
}

nonisolated public struct ThemeStop: Hashable, Sendable {
  public var x: Double
  public var y: Double
  public var color: RGB
  public var lightness: Double

  public init(x: Double, y: Double, color: RGB, lightness: Double) {
    self.x = x
    self.y = y
    self.color = color
    self.lightness = lightness
  }
}

nonisolated public enum ThemeMode: String, CaseIterable, Identifiable, Sendable {
  case light, dark, auto

  public var id: Self { self }

  public var title: String {
    switch self {
    case .light: String(localized: "Light")
    case .dark: String(localized: "Dark")
    case .auto: String(localized: "Match System")
    }
  }
}

nonisolated public enum ThemeTexture: String, CaseIterable, Identifiable, Sendable {
  case grain, sand, denim, tweed

  public var id: Self { self }

  public var title: String {
    switch self {
    case .grain: String(localized: "Grain")
    case .sand: String(localized: "Sand")
    case .denim: String(localized: "Denim")
    case .tweed: String(localized: "Tweed")
    }
  }
}

nonisolated public enum ThemeChange: Hashable, Sendable {
  case addStop
  case removeStop(Int)
  case stopAt(Int, x: Double, y: Double)
  case stopLightness(Int, Double)
  case angle(Double)
  case texture(ThemeTexture)
  case intensity(Double)
  case translucency(Double)
  case grain(Double)
  case mode(ThemeMode)
}

public protocol ThemeMaker {
  func own(color: String?, custom: String?, presets: String?, dark: Bool) -> SavedTheme?
  func read(_ json: String, dark: Bool) -> SavedTheme?
  func preset(_ color: String, in presets: String?, dark: Bool) -> SavedTheme?
  func starting(swatch: String, dark: Bool) -> SavedTheme?
  func edit(_ json: String, _ change: ThemeChange, dark: Bool) -> SavedTheme?
  func presets(_ presets: String?, setting color: String, to theme: String?) -> String?
}

nonisolated public enum ThemeChoice {
  public static let custom = "custom"
  public static let maxStops = 3
}

extension SettingsServices {
  public var themeLocked: Bool { value(.color) == .unset && sync.isEnabled }

  public func ownTheme(dark: Bool) -> SavedTheme? {
    themes?.own(color: text(.color), custom: text(.customTheme), presets: text(.presetThemes), dark: dark)
  }

  public func editedPreset(_ preset: SpacePreset, dark: Bool = false) -> SavedTheme? {
    themes?.preset(preset.rawValue, in: text(.presetThemes), dark: dark)
  }

  public func chosenLook(syncEnabled: Bool) -> SpaceLook? {
    guard let color = text(.color) else { return syncEnabled ? nil : .defaultLook }
    if let look = SavedTheme.look(ownTheme(dark:), preset: SpacePreset(rawValue: color)) { return look }
    return SpacePreset(rawValue: color).map(SpaceLook.init(preset:)) ?? .defaultLook
  }

  public func chosenDark(syncEnabled: Bool, macAppearance: String?) -> Bool? {
    switch choice(.schemeChoice, as: SchemeChoice.self) {
    case .light: false
    case .dark: true
    case .system: nil
    case .matchMac: syncEnabled ? ["light": false, "dark": true][macAppearance ?? ""] : nil
    }
  }

  public func appliedDark(syncEnabled: Bool, macAppearance: String?, macTheme: (Bool) -> SavedTheme? = { _ in nil }) -> Bool? {
    func theme(_ dark: Bool) -> SavedTheme? {
      if value(.color) != .unset { return ownTheme(dark: dark) }
      return syncEnabled ? macTheme(dark) : nil
    }
    let chosen = chosenDark(syncEnabled: syncEnabled, macAppearance: macAppearance)
    if let chosen { return theme(chosen)?.shownDark ?? chosen }
    guard let light = theme(false)?.shownDark, let dark = theme(true)?.shownDark else { return nil }
    return light == dark ? light : nil
  }

  public func selectedSwatch(shown: SpaceLook) -> String? {
    if let color = text(.color) { return color }
    guard let preset = shown.preset, editedPreset(preset) == nil else { return nil }
    return preset.rawValue
  }

  public func editedChoice(shown: SpaceLook) -> String {
    text(.color) ?? shown.preset?.rawValue ?? ThemeChoice.custom
  }

  public func startingTheme(shown: SpaceLook, dark: Bool) -> SavedTheme? {
    ownTheme(dark: dark) ?? shown.themeJSON.flatMap { themes?.read($0, dark: dark) } ?? themes?.starting(swatch: shown.swatch.hexString, dark: dark)
  }

  public func chooseCustomTheme(shown: SpaceLook) {
    if text(.color) == ThemeChoice.custom, text(.customTheme) != nil { return }
    guard let json = text(.customTheme) ?? shown.themeJSON ?? themes?.starting(swatch: shown.swatch.hexString, dark: false)?.json else { return }
    set(.customTheme, to: .text(json))
    set(.color, to: .text(ThemeChoice.custom))
  }

  public func saveTheme(_ json: String, for target: String) {
    if themeLocked { return }
    let edited = text(.color) ?? target
    if edited == ThemeChoice.custom {
      set(.customTheme, to: .text(json))
    } else {
      guard let presets = themes?.presets(text(.presetThemes), setting: edited, to: json) else { return }
      set(.presetThemes, to: .text(presets))
    }
    set(.color, to: .text(edited))
  }

  public func resetPresetTheme(_ preset: SpacePreset) {
    if themeLocked { return }
    guard let presets = themes?.presets(text(.presetThemes), setting: preset.rawValue, to: nil) else { return }
    set(.presetThemes, to: .text(presets))
  }

  public func matchMyMac(_ on: Bool, shown: SpaceLook) {
    if on { return set(.color, to: .unset) }
    if let preset = shown.preset { return set(.color, to: .text(preset.rawValue)) }
    guard let json = shown.themeJSON else { return set(.color, to: .text(SpacePreset.plum.rawValue)) }
    set(.customTheme, to: .text(json))
    set(.color, to: .text(ThemeChoice.custom))
  }

  public func stopMatching(shown: SpaceLook) {
    if shown.themeJSON != nil, text(.customTheme) != nil { return set(.color, to: .text(ThemeChoice.custom)) }
    matchMyMac(false, shown: shown)
  }
}
