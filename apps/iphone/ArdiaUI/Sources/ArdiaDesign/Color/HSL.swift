import Foundation

nonisolated public struct HSL: Hashable, Sendable {
  public var hue: Double
  public var saturation: Double
  public var lightness: Double

  public init(hue: Double, saturation: Double, lightness: Double) {
    self.hue = hue
    self.saturation = saturation
    self.lightness = lightness
  }

  public init(_ rgb: RGB) {
    let high = max(rgb.red, rgb.green, rgb.blue)
    let low = min(rgb.red, rgb.green, rgb.blue)
    let lightness = (high + low) / 2
    let delta = high - low
    guard delta > 0 else {
      self.init(hue: 0, saturation: 0, lightness: lightness)
      return
    }
    let saturation = lightness > 0.5 ? delta / (2 - high - low) : delta / (high + low)
    let sixths: Double =
      if high == rgb.red { (rgb.green - rgb.blue) / delta + (rgb.green < rgb.blue ? 6 : 0) }
      else if high == rgb.green { (rgb.blue - rgb.red) / delta + 2 }
      else { (rgb.red - rgb.green) / delta + 4 }
    self.init(hue: sixths / 6, saturation: saturation, lightness: lightness)
  }

  public var rgb: RGB {
    guard saturation != 0 else { return RGB(red: lightness, green: lightness, blue: lightness) }
    let q = lightness < 0.5 ? lightness * (1 + saturation) : lightness + saturation - lightness * saturation
    let p = 2 * lightness - q
    func channel(_ offset: Double) -> Double {
      var t = offset
      if t < 0 { t += 1 }
      if t > 1 { t -= 1 }
      if t < 1.0 / 6 { return p + (q - p) * 6 * t }
      if t < 0.5 { return q }
      if t < 2.0 / 3 { return p + (q - p) * (2.0 / 3 - t) * 6 }
      return p
    }
    return RGB(red: channel(hue + 1.0 / 3), green: channel(hue), blue: channel(hue - 1.0 / 3))
  }
}
