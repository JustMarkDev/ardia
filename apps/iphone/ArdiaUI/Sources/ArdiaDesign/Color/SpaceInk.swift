import CoreGraphics
import Foundation

nonisolated public struct SpaceAccent: Hashable, Sendable {
  public let fill: RGB
  public let ink: RGB
  public let glyph: RGB
  public let onFill: RGB
  public let wash: RGBA
}

nonisolated public struct MenuTint: Hashable, Sendable {
  public let accent: RGB
  public let wash: RGBA
}

nonisolated public enum SpaceInk {
  public enum Contrast {
    public static let text = 4.5
    public static let largeText = 3.0
    public static let glyph = 3.0
    public static let whiteOnDeepenedFill = 3.3
  }

  public static let neutralFillsLight = [RGB(hex: 0xFFFFFF), RGB(hex: 0xF2F2F7), RGB(hex: 0xFFFFFF)]
  public static let neutralFillsDark = [RGB(hex: 0x000000), RGB(hex: 0x1C1C1E), RGB(hex: 0x2C2C2E)]
  public static let menuSurfacesLight = [RGB(hex: 0xFFFFFF), RGB(hex: 0xD1D1D6)]
  public static let menuSurfacesDark = [RGB(hex: 0x1C1C1E), RGB(hex: 0x48484A)]
  public static let glassTintShare = 0.15

  static let accentSearchStep = 0.02
  static let washAlphaNeutral = 0.08
  static let washAlphaLight = 0.12
  static let washAlphaDark = 0.22

  public static func accent(for look: SpaceLook, dark: Bool) -> SpaceAccent {
    if look.isNeutral {
      let fill = dark ? RGB(hex: 0xF2F2F7) : RGB(hex: 0x1C1C1E)
      return SpaceAccent(fill: fill, ink: fill, glyph: fill, onFill: dark ? .black : .white, wash: RGBA(fill, alpha: washAlphaNeutral))
    }
    let takesWhite = RGB.white.contrast(with: look.tint) >= Contrast.whiteOnDeepenedFill
    let fill = takesWhite ? legible(look.tint, against: [.white], toward: .black, minimum: Contrast.text) : look.tint.snapped
    let backdrops = accentBackdrops(for: look, dark: dark)
    let base = dark ? look.swatch : look.tint
    let toward: RGB = dark ? .white : .black
    return SpaceAccent(
      fill: fill,
      ink: legible(base, against: backdrops, toward: toward, minimum: Contrast.text),
      glyph: legible(base, against: backdrops, toward: toward, minimum: Contrast.glyph),
      onFill: takesWhite ? .white : .black,
      wash: RGBA(look.tint, alpha: dark ? washAlphaDark : washAlphaLight)
    )
  }

  public static func accentBackdrops(for look: SpaceLook, dark: Bool) -> [RGB] {
    (dark ? neutralFillsDark : neutralFillsLight) + [windowTintStops(for: look, dark: dark).0]
  }

  public static func legible(_ color: RGB, against backdrops: [RGB], toward: RGB, minimum: Double) -> RGB {
    func worst(_ candidate: RGB) -> Double {
      backdrops.map { candidate.contrast(with: $0) }.min() ?? .infinity
    }
    var amount = 0.0
    var candidate = color.snapped
    while worst(candidate) < minimum, amount < 1 {
      amount = min(1, amount + accentSearchStep)
      candidate = color.mixed(with: toward, amount: amount).snapped
    }
    return candidate
  }

  public static func windowTintStops(for look: SpaceLook, dark: Bool) -> (RGB, RGB) {
    let alpha = (look.isNeutral ? 0.12 : 0.36) * (dark ? 0.5 : 0.75)
    let inactiveLight = RGB(red: 235.0 / 255, green: 231.0 / 255, blue: 230.0 / 255)
    let inactiveDark = RGB(red: 40.7 / 255, green: 33.1 / 255, blue: 31.8 / 255)
    let under = dark ? inactiveDark.mixed(with: .black, amount: 0.4) : RGB.white.mixed(with: inactiveLight, amount: 0.2)
    var lighter = HSL(look.tint)
    lighter.lightness = (lighter.lightness + 0.25).unitClamped
    return (under.mixed(with: look.tint, amount: alpha).snapped, under.mixed(with: lighter.rgb, amount: alpha).snapped)
  }

  public static func loadingLine(for look: SpaceLook, dark: Bool, incognito: Bool) -> RGB {
    if incognito { return dark ? RGB(hex: 0xF2F2F7) : RGB(hex: 0x1C1C1E) }
    return accent(for: look, dark: dark).ink
  }

  public static func glassTint(for look: SpaceLook, incognito: Bool) -> RGBA? {
    guard !incognito, !look.isNeutral else { return nil }
    return RGBA(look.tint, alpha: glassTintShare)
  }
}
