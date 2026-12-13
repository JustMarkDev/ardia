import SwiftUI
#if os(iOS)
  import UIKit
#endif

extension Color {
  nonisolated init(systemHex value: UInt32, opacity: Double = 1) {
    self.init(
      .sRGB,
      red: Double((value >> 16) & 0xFF) / 255,
      green: Double((value >> 8) & 0xFF) / 255,
      blue: Double(value & 0xFF) / 255,
      opacity: opacity
    )
  }

  nonisolated static func adaptive(light: UInt32, dark: UInt32) -> Color {
    #if os(iOS)
      Color(uiColor: UIColor { traits in
        let value = traits.userInterfaceStyle == .dark ? dark : light
        return UIColor(
          red: CGFloat((value >> 16) & 0xFF) / 255,
          green: CGFloat((value >> 8) & 0xFF) / 255,
          blue: CGFloat(value & 0xFF) / 255,
          alpha: 1
        )
      })
    #else
      Color(systemHex: light)
    #endif
  }
}
