import CoreGraphics
import Foundation
import SwiftUI

nonisolated extension SpaceInk {
  struct GradientStop {
    let hueShift: Double
    let saturation: Double
    let lightness: Double
  }

  static let startStopsLight = [
    GradientStop(hueShift: -0.05, saturation: 0.30, lightness: 0.70),
    GradientStop(hueShift: 0, saturation: 0.28, lightness: 0.60),
    GradientStop(hueShift: 0.05, saturation: 0.32, lightness: 0.50),
  ]
  static let startStopsDark = [
    GradientStop(hueShift: -0.06, saturation: 0.34, lightness: 0.15),
    GradientStop(hueShift: 0, saturation: 0.30, lightness: 0.10),
    GradientStop(hueShift: 0.05, saturation: 0.42, lightness: 0.19),
  ]
  static let neutralStartSaturation = 0.05

  public static func startGradient(for look: SpaceLook, dark: Bool, incognito: Bool) -> [RGB] {
    if incognito { return IncognitoColors.startGradient.map(\.rgb) }
    let hue = HSL(look.swatch).hue
    return (dark ? startStopsDark : startStopsLight).map { stop in
      var shifted = (hue + stop.hueShift).truncatingRemainder(dividingBy: 1)
      if shifted < 0 { shifted += 1 }
      let saturation = look.isNeutral ? neutralStartSaturation : stop.saturation
      return HSL(hue: shifted, saturation: saturation, lightness: stop.lightness).rgb.snapped
    }
  }

  public static func diagonalAngleDegrees(for size: CGSize) -> Double {
    guard size.width > 0, size.height > 0 else { return 180 }
    return 180 - atan2(Double(size.width), Double(size.height)) * 180 / .pi
  }

  public static func diagonalPoints(for size: CGSize) -> (start: UnitPoint, end: UnitPoint) {
    guard size.width > 0, size.height > 0 else { return (.top, .bottom) }
    let radians = diagonalAngleDegrees(for: size) * .pi / 180
    let width = Double(size.width)
    let height = Double(size.height)
    let dx = sin(radians)
    let dy = -cos(radians)
    let length = abs(width * dx) + abs(height * dy)
    let halfX = dx * length / 2
    let halfY = dy * length / 2
    return (
      UnitPoint(x: (width / 2 - halfX) / width, y: (height / 2 - halfY) / height),
      UnitPoint(x: (width / 2 + halfX) / width, y: (height / 2 + halfY) / height)
    )
  }
}

public struct SpaceGradient: View {
  let colors: [RGB]
  let theme: ThemeDrawing?

  public init(look: SpaceLook, incognito: Bool, dark: Bool) {
    colors = SpaceInk.startGradient(for: look, dark: dark, incognito: incognito)
    theme = incognito ? nil : look.theme(dark: dark)
  }

  public var body: some View {
    GeometryReader { proxy in
      if let theme {
        ThemeDrawingView(drawing: theme)
      } else {
        let points = SpaceInk.diagonalPoints(for: proxy.size)
        LinearGradient(colors: colors.map { RGBA($0).color }, startPoint: points.start, endPoint: points.end)
      }
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }
}
