import ArdiaDesign

nonisolated enum PageStatusColor {
  static let nightShadeSurface = RGB(red: 0x29 / 255.0, green: 0x29 / 255.0, blue: 0x29 / 255.0)

  static func color(themeColor: RGB?, backgroundColor: RGB?, failed: Bool, painted: Bool, fullscreen: Bool, nightShade: Bool = false) -> RGB? {
    guard painted, !failed, !fullscreen else { return nil }
    if nightShade { return nightShadeSurface }
    return themeColor ?? backgroundColor
  }
}
