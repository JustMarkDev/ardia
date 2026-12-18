import ArdiaCoreKit
import ArdiaDesign
import ArdiaSettings
import Foundation

struct LiveThemeMaker: ThemeMaker {
  func own(color: String?, custom: String?, presets: String?, dark: Bool) -> SavedTheme? {
    ownTheme(color: color, customTheme: custom, presetThemes: presets, materialYou: false, appDark: dark).map(Self.saved)
  }

  func read(_ json: String, dark: Bool) -> SavedTheme? {
    readTheme(json: json, appDark: dark).map(Self.saved)
  }

  func preset(_ color: String, in presets: String?, dark: Bool) -> SavedTheme? {
    presetTheme(presetThemes: presets, color: color, appDark: dark).map(Self.saved)
  }

  func starting(swatch: String, dark: Bool) -> SavedTheme? {
    startingTheme(swatch: swatch, appDark: dark).map(Self.saved)
  }

  func edit(_ json: String, _ change: ThemeChange, dark: Bool) -> SavedTheme? {
    editTheme(json: json, edit: Self.edit(change), appDark: dark).map(Self.saved)
  }

  func presets(_ presets: String?, setting color: String, to theme: String?) -> String? {
    withPresetTheme(presetThemes: presets, color: color, theme: theme)
  }

  static func edit(_ change: ThemeChange) -> ThemeEdit {
    let at = { (index: Int) in UInt32(clamping: index) }
    return switch change {
    case .addStop: .addStop
    case .removeStop(let index): .removeStop(index: at(index))
    case .stopAt(let index, let x, let y): .stopAt(index: at(index), x: x, y: y)
    case .stopLightness(let index, let lightness): .stopLightness(index: at(index), lightness: lightness)
    case .angle(let degrees): .angle(degrees: degrees)
    case .texture(let texture): .texture(name: texture.rawValue)
    case .intensity(let amount): .intensity(amount: amount)
    case .translucency(let amount): .translucency(amount: amount)
    case .grain(let amount): .grain(amount: amount)
    case .mode(let mode): .mode(name: mode.rawValue)
    }
  }

  nonisolated static func saved(_ theme: StoredTheme) -> SavedTheme {
    SavedTheme(
      json: theme.json, accent: theme.accent, palette: theme.palette,
      mode: ArdiaSettings.ThemeMode(rawValue: theme.mode) ?? .auto, texture: ThemeTexture(rawValue: theme.texture) ?? .grain,
      intensity: theme.intensity, translucency: theme.translucency, grain: theme.grain, angle: theme.angle, editsDark: theme.editsDark,
      shownDark: theme.shownDark, keptReadable: theme.keptReadable,
      stops: theme.stops.map { ThemeStop(x: $0.x, y: $0.y, color: RGB(hexString: $0.hex) ?? .black, lightness: $0.lightness) },
      drawing: drawing(theme))
  }

  nonisolated static func drawing(_ theme: StoredTheme) -> ArdiaDesign.ThemeDrawing {
    let rgb = { (hex: String) in RGB(hexString: hex) ?? .black }
    let drawn = theme.drawing
    return ArdiaDesign.ThemeDrawing(
      under: rgb(drawn.under), ramp: drawn.ramp.map(rgb), overlay: drawn.overlay.map(rgb),
      overlayAlpha: drawn.overlayAlpha, angle: drawn.angle, layerAlpha: drawn.layerAlpha, texture: drawn.texture, grainAlpha: drawn.grainAlpha)
  }

  nonisolated static func macLook(_ profile: ViewProfile?) -> SpaceLook? {
    guard let profile else { return nil }
    if let theme = profile.theme, let look = SavedTheme.look({ spaceTheme(theme: theme, appDark: $0).map(saved) }) { return look }
    return LiveDeckSource.look(for: profile.color)
  }
}
