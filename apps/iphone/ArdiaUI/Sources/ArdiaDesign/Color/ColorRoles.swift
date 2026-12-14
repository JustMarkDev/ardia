import SwiftUI
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

nonisolated public struct SchemeColor: Hashable, Sendable {
  public let light: RGBA
  public let dark: RGBA

  public init(light: RGBA, dark: RGBA) {
    self.light = light
    self.dark = dark
  }

  public init(_ both: RGBA) {
    self.init(light: both, dark: both)
  }

  public func resolved(for scheme: ColorScheme) -> RGBA {
    scheme == .dark ? dark : light
  }

  public var style: some ShapeStyle {
    SchemeColorProvider(light: light, dark: dark)
  }

  public var color: Color {
    let light = light
    let dark = dark
    #if canImport(UIKit)
    return Color(uiColor: UIColor { traits in (traits.userInterfaceStyle == .dark ? dark : light).platformColor })
    #else
    return Color(nsColor: NSColor(name: nil) { appearance in
      let isDark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
      return (isDark ? dark : light).platformColor
    })
    #endif
  }
}

nonisolated public struct RGBA: Hashable, Sendable {
  public let rgb: RGB
  public let alpha: Double

  public init(_ rgb: RGB, alpha: Double = 1) {
    self.rgb = rgb
    self.alpha = alpha
  }

  public init(hex: UInt32, alpha: Double = 1) {
    self.init(RGB(hex: hex), alpha: alpha)
  }

  public init(red: Int, green: Int, blue: Int, alpha: Double = 1) {
    self.init(RGB(red: Double(red) / 255, green: Double(green) / 255, blue: Double(blue) / 255), alpha: alpha)
  }

  public var color: Color {
    Color(.sRGB, red: rgb.red, green: rgb.green, blue: rgb.blue, opacity: alpha)
  }

  #if canImport(UIKit)
  var platformColor: UIColor {
    UIColor(red: rgb.red, green: rgb.green, blue: rgb.blue, alpha: alpha)
  }
  #else
  var platformColor: NSColor {
    NSColor(srgbRed: rgb.red, green: rgb.green, blue: rgb.blue, alpha: alpha)
  }
  #endif

  public func composited(over backdrop: RGB) -> RGB {
    backdrop.mixed(with: rgb, amount: alpha)
  }
}

nonisolated private struct SchemeColorProvider: ShapeStyle, Hashable {
  let light: RGBA
  let dark: RGBA

  func resolve(in environment: EnvironmentValues) -> Color.Resolved {
    let chosen = environment.colorScheme == .dark ? dark : light
    return Color.Resolved(
      colorSpace: .sRGB,
      red: Float(chosen.rgb.red),
      green: Float(chosen.rgb.green),
      blue: Float(chosen.rgb.blue),
      opacity: Float(chosen.alpha)
    )
  }
}

nonisolated public enum ColorRoles {
  public static let barInk = SchemeColor(light: RGBA(red: 14, green: 15, blue: 16, alpha: 0.9), dark: RGBA(.white, alpha: 0.8))
  public static let barSecondaryInk = SchemeColor(light: RGBA(.black, alpha: 0.5), dark: RGBA(.white, alpha: 0.5))
  public static let notSecure = SchemeColor(light: RGBA(hex: 0xFF3B30), dark: RGBA(hex: 0xFF453A))
  public static let formAccent = SchemeColor(light: RGBA(hex: 0x007AFF), dark: RGBA(hex: 0x0A84FF))
  public static let warningTile = SchemeColor(RGBA(hex: 0xFFB224))
  public static let warningGlyph = SchemeColor(RGBA(hex: 0x1C1C1E))
  public static let rowIconInk = SchemeColor(light: RGBA(.black, alpha: 0.42), dark: RGBA(.white, alpha: 0.5))
  public static let tertiaryInk = SchemeColor(light: RGBA(.black, alpha: 0.3), dark: RGBA(.white, alpha: 0.3))
  public static let warningInk = SchemeColor(light: RGBA(red: 184, green: 89, blue: 0), dark: RGBA(red: 255, green: 158, blue: 10))
  public static let appIconFill = RGBA(hex: 0xF8F3E1)
  public static let loadingLineIncognito = SchemeColor(light: RGBA(hex: 0x1C1C1E), dark: RGBA(hex: 0xF2F2F7))
  public static let settingsSwitchTint = Color.green
  public static let cardSurface = SchemeColor(light: RGBA(.white), dark: RGBA(hex: 0x1C1C1E))
  public static let canvasSurface = SchemeColor(light: RGBA(.white), dark: RGBA(.black))
  public static let groupedCanvasSurface = SchemeColor(light: RGBA(hex: 0xF2F2F7), dark: RGBA(.black))
  public static let subtitleInk = SchemeColor(light: RGBA(red: 60, green: 60, blue: 67, alpha: 0.88), dark: RGBA(red: 235, green: 235, blue: 245, alpha: 0.8))
  public static let brandAccent = SchemeColor(light: RGBA(hex: 0x0F182C), dark: RGBA(hex: 0xDCCBD8))
  public static let onBrandAccent = SchemeColor(light: RGBA(.white), dark: RGBA(hex: 0x0F182C))
  public static let previewDarkPage = RGBA(RGB(red: 0.11, green: 0.11, blue: 0.11))
  public static let previewPlaceholderStrong = RGBA(RGB(red: 0.85, green: 0.85, blue: 0.85))
  public static let previewPlaceholderMuted = RGBA(RGB(red: 0.3, green: 0.3, blue: 0.3))
  public static let classicBarSurface = SchemeColor(light: RGBA(RGB(red: 0.96, green: 0.96, blue: 0.96)), dark: RGBA(RGB(red: 0.17, green: 0.17, blue: 0.17)))
  public static let themePadCenter = RGBA(RGB(red: 0.6, green: 0.6, blue: 0.6))
}

nonisolated public enum IncognitoColors {
  public static let panel = RGBA(hex: 0x121214)
  public static let deckBackdropTop = RGBA(hex: 0x1A1A1E)
  public static let deckBackdropBottom = RGBA(hex: 0x0E0E10)
  public static let cardFill = RGBA(hex: 0x1C1D22)
  public static let caption = RGBA(red: 235, green: 235, blue: 245, alpha: 0.5)
  public static let toggleWord = RGBA(red: 235, green: 235, blue: 245, alpha: 0.55)
  public static let startGradient = [RGBA(hex: 0x232327), RGBA(hex: 0x141416), RGBA(hex: 0x202024)]
}
