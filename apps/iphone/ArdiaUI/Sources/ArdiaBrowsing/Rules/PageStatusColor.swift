import ArdiaDesign

nonisolated enum PageStatusColor {
  static func color(themeColor: RGB?, backgroundColor: RGB?, failed: Bool, painted: Bool, fullscreen: Bool) -> RGB? {
    guard painted, !failed, !fullscreen else { return nil }
    return themeColor ?? backgroundColor
  }
}
