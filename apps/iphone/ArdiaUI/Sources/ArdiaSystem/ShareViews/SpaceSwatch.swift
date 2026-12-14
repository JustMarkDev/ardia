import ArdiaDesign
import SwiftUI

public nonisolated enum SpaceSwatch {
  public static let presets: [String: UInt32] = Dictionary(
    uniqueKeysWithValues: SpacePreset.allCases.map { ($0.rawValue, $0.swatch.hexValue) }
  )
  public static let fallback: UInt32 = SpacePreset.plum.swatch.hexValue

  public static func hex(for color: String?) -> UInt32 {
    guard let color else { return fallback }
    if color.hasPrefix("#"), let value = UInt32(color.dropFirst(), radix: 16), color.utf8.count == 7 { return value }
    return presets[color.lowercased()] ?? fallback
  }

  public static func color(for name: String?) -> Color {
    Color(systemHex: hex(for: name))
  }
}
