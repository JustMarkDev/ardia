import ArdiaDesign
import CoreGraphics

nonisolated enum SyncSketch {
  static let macWidth: CGFloat = 250
  static let macHeight: CGFloat = 168
  static let macTrailing: CGFloat = 46
  static let macBottom: CGFloat = 40
  static let macRadius: CGFloat = 12
  static let sidebarWidth: CGFloat = 84
  static let sidebarPadding: CGFloat = 10
  static let sidebarGap: CGFloat = 7
  static let light: CGFloat = 7
  static let lightGap: CGFloat = 4
  static let tabSwatch: CGFloat = 9
  static let tabSwatchRadius: CGFloat = 2.5
  static let tabGap: CGFloat = 5
  static let tabBar: CGFloat = 5
  static let qr: CGFloat = 74
  static let qrGap: CGFloat = 8
  static let lineWide: CGFloat = 90
  static let lineNarrow: CGFloat = 64
  static let phoneWidth: CGFloat = 92
  static let phoneHeight: CGFloat = 186
  static let phoneRadius: CGFloat = 22
  static let phoneScreenInset: CGFloat = 4
  static let phoneBody = RGBA(hex: 0x141414)
  static let phoneScreen = RGBA(hex: 0x383838)
  static let notchWidth: CGFloat = 28
  static let notchHeight: CGFloat = 8
  static let notchTop: CGFloat = 10
  static let finder: CGFloat = 58
  static let finderArmShare: CGFloat = 0.28
  static let finderStroke: CGFloat = 3
  static let finderQr: CGFloat = 40
  static let finderQrOpacity = 0.85
  static let check: CGFloat = 30
  static let trafficLights = [RGBA(hex: 0xFF5F57), RGBA(hex: 0xFEBC2E), RGBA(hex: 0x28C840)]
  static let tabs: [(look: SpacePreset, width: CGFloat)] = [(.blue, 44), (.pink, 36), (.orange, 48), (.green, 30), (.purple, 40)]
  static let macShadow = RGBA(.black, alpha: 0.18)
  static let phoneShadow = RGBA(.black, alpha: 0.25)

  static var frame: CGSize {
    CGSize(width: macWidth + macTrailing, height: macHeight + macBottom)
  }
}
