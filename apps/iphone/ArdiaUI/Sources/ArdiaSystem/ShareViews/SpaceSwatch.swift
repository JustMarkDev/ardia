import SwiftUI

public nonisolated enum SpaceSwatch {
  public static let presets: [String: UInt32] = [
    "plum": 0xC07A98,
    "blue": 0x4691C3,
    "purple": 0x7873AF,
    "pink": 0xD37B8B,
    "red": 0xC1575C,
    "orange": 0xD87249,
    "yellow": 0xE3AC38,
    "green": 0x3EB489,
    "neutral": 0x8E8E93,
  ]
  public static let fallback: UInt32 = 0xC07A98

  public static func hex(for color: String?) -> UInt32 {
    guard let color else { return fallback }
    if color.hasPrefix("#"), let value = UInt32(color.dropFirst(), radix: 16), color.utf8.count == 7 { return value }
    return presets[color.lowercased()] ?? fallback
  }

  public static func color(for name: String?) -> Color {
    Color(systemHex: hex(for: name))
  }
}
