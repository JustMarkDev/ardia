import SwiftUI

public enum SettingsTint {
  public static let neutral = RGB(hex: 0x86888D)
  public static let red = RGB(hex: 0xFF5A5F)
  public static let orange = RGB(hex: 0xFF901A)
  public static let yellow = RGB(hex: 0xFFC829)
  public static let blue = RGB(hex: 0x458AFF)
  public static let deepBlue = RGB(hex: 0x007AFF)
  public static let purple = RGB(hex: 0xB059EE)
  public static let green = RGB(hex: 0x3EA82E)
  public static let indigo = RGB(hex: 0x5856D6)
  public static let teal = RGB(hex: 0x30B0C7)
}

public struct SettingsIconTile: View {
  nonisolated public static let side: CGFloat = 29

  let systemImage: String
  let tint: RGB
  let baseSide: CGFloat

  @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

  public init(systemImage: String, tint: RGB, baseSide: CGFloat = SettingsIconTile.side) {
    self.systemImage = systemImage
    self.tint = tint
    self.baseSide = baseSide
  }

  public static func side(base: CGFloat, scale: CGFloat) -> CGFloat {
    base * min(max(scale, 0), DynamicTypeCap.settingsTile)
  }

  public var body: some View {
    let side = Self.side(base: baseSide, scale: scale)
    Image(systemName: systemImage)
      .font(.system(size: side * 0.52, weight: .medium))
      .symbolRenderingMode(.monochrome)
      .foregroundStyle(.white)
      .frame(width: side, height: side)
      .background(RGBA(tint).color.gradient, in: .rect(cornerRadius: side * 0.26, style: .continuous))
      .accessibilityHidden(true)
  }
}

#Preview("Settings Icon Tiles") {
  HStack {
    SettingsIconTile(systemImage: "hand.raised.fill", tint: SettingsTint.red)
    SettingsIconTile(systemImage: "eye.slash.fill", tint: SettingsTint.yellow)
    SettingsIconTile(systemImage: "magnifyingglass", tint: SettingsTint.deepBlue)
    SettingsIconTile(systemImage: "macbook.and.iphone", tint: SettingsTint.blue, baseSide: 64)
  }
  .padding()
}
