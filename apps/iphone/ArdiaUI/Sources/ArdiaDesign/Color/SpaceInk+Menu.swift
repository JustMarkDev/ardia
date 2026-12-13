import Foundation

nonisolated extension SpaceInk {
  public struct MenuBand: Sendable {
    public let accentLightness: ClosedRange<Double>
    public let accentChroma: Double
    public let washLightness: Double
    public let washChroma: Double
    public let washAlpha: Double
  }

  public static let menuInkContrast = 4.5
  public static let menuBandLight = MenuBand(accentLightness: 0.42...0.55, accentChroma: 0.14, washLightness: 0.93, washChroma: 0.05, washAlpha: 0.6)
  public static let menuBandDark = MenuBand(accentLightness: 0.8...0.88, accentChroma: 0.1, washLightness: 0.3, washChroma: 0.035, washAlpha: 0.65)

  public static func menuTint(space: RGB, dark: Bool) -> MenuTint {
    let color = OKLCH(space.clamped)
    return MenuTint(accent: readableMenuAccent(color, dark: dark), wash: menuWash(color, dark: dark))
  }

  public static func spaceWash(space: RGB, dark: Bool) -> RGBA {
    menuWash(OKLCH(space.clamped), dark: dark)
  }

  public static func plusMenuSpace(enabled: Bool, incognito: Bool, space: RGB) -> RGB? {
    enabled && !incognito ? space : nil
  }

  static func readableMenuAccent(_ space: OKLCH, dark: Bool) -> RGB {
    let band = dark ? menuBandDark : menuBandLight
    let surfaces = dark ? menuSurfacesDark : menuSurfacesLight
    let chroma = min(space.chroma, band.accentChroma)
    var lightness = min(max(space.lightness, band.accentLightness.lowerBound), band.accentLightness.upperBound)
    var accent = OKLCH(lightness: lightness, chroma: chroma, hue: space.hue).gamutMappedRGB
    func weakest(_ ink: RGB) -> Double { surfaces.map { $0.contrast(with: ink) }.min() ?? .infinity }
    while weakest(accent) < menuInkContrast, lightness > 0, lightness < 1 {
      lightness += dark ? 0.01 : -0.01
      accent = OKLCH(lightness: lightness, chroma: chroma, hue: space.hue).gamutMappedRGB
    }
    return accent
  }

  static func menuWash(_ space: OKLCH, dark: Bool) -> RGBA {
    let band = dark ? menuBandDark : menuBandLight
    let solid = OKLCH(lightness: band.washLightness, chroma: min(space.chroma, band.washChroma), hue: space.hue).gamutMappedRGB
    return RGBA(solid, alpha: band.washAlpha)
  }
}
