import Foundation

nonisolated public struct OKLCH: Hashable, Sendable {
  public var lightness: Double
  public var chroma: Double
  public var hue: Double

  public init(lightness: Double, chroma: Double, hue: Double) {
    self.lightness = lightness
    self.chroma = chroma
    self.hue = hue
  }

  public init(_ rgb: RGB) {
    let lab = OKLab.from(rgb)
    self.init(lightness: lab.l, chroma: hypot(lab.a, lab.b), hue: atan2(lab.b, lab.a))
  }

  private static let chromaStep = 0.004
  private static let gamutSlack = 1e-4

  public var gamutMappedRGB: RGB {
    var chroma = chroma
    while chroma > 0 {
      let candidate = OKLab.toLinearSRGB(l: lightness, a: chroma * cos(hue), b: chroma * sin(hue))
      let channels = [candidate.red, candidate.green, candidate.blue]
      if channels.allSatisfy({ $0 >= -Self.gamutSlack && $0 <= 1 + Self.gamutSlack }) { return candidate.clamped.snapped }
      chroma -= Self.chromaStep
    }
    return OKLab.toLinearSRGB(l: lightness, a: 0, b: 0).clamped.snapped
  }
}

nonisolated enum OKLab {
  struct Lab {
    let l: Double
    let a: Double
    let b: Double
  }

  static func decode(_ value: Double) -> Double {
    let magnitude = abs(value)
    let linear = magnitude <= 0.04045 ? magnitude / 12.92 : pow((magnitude + 0.055) / 1.055, 2.4)
    return value < 0 ? -linear : linear
  }

  static func encode(_ value: Double) -> Double {
    let magnitude = abs(value)
    let gamma = magnitude <= 0.0031308 ? magnitude * 12.92 : 1.055 * pow(magnitude, 1 / 2.4) - 0.055
    return value < 0 ? -gamma : gamma
  }

  static func from(_ rgb: RGB) -> Lab {
    let r = decode(rgb.red)
    let g = decode(rgb.green)
    let b = decode(rgb.blue)
    let l = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
    let m = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
    let s = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
    return Lab(
      l: 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
      a: 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
      b: 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
    )
  }

  static func toLinearSRGB(l lightness: Double, a: Double, b: Double) -> RGB {
    let l = pow(lightness + 0.3963377774 * a + 0.2158037573 * b, 3)
    let m = pow(lightness - 0.1055613458 * a - 0.0638541728 * b, 3)
    let s = pow(lightness - 0.0894841775 * a - 1.291485548 * b, 3)
    return RGB(
      red: encode(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
      green: encode(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
      blue: encode(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s)
    )
  }
}
