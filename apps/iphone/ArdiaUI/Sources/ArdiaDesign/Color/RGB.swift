import Foundation

nonisolated public struct RGB: Hashable, Sendable, CustomStringConvertible {
  public var red: Double
  public var green: Double
  public var blue: Double

  public init(red: Double, green: Double, blue: Double) {
    self.red = red
    self.green = green
    self.blue = blue
  }

  public init(hex: UInt32) {
    self.init(
      red: Double((hex >> 16) & 0xFF) / 255,
      green: Double((hex >> 8) & 0xFF) / 255,
      blue: Double(hex & 0xFF) / 255
    )
  }

  public init?(hexString: String) {
    var text = Substring(hexString.trimmingCharacters(in: .whitespaces))
    if text.hasPrefix("#") { text = text.dropFirst() }
    let digits = text.count == 3 ? String(text.flatMap { [$0, $0] }) : String(text.prefix(6))
    guard digits.count == 6, digits.allSatisfy(\.isHexDigit), let value = UInt32(digits, radix: 16) else { return nil }
    self.init(hex: value)
  }

  public static let white = RGB(red: 1, green: 1, blue: 1)
  public static let black = RGB(red: 0, green: 0, blue: 0)

  public var clamped: RGB {
    RGB(red: red.unitClamped, green: green.unitClamped, blue: blue.unitClamped)
  }

  public var snapped: RGB {
    RGB(red: Double(red.byte) / 255, green: Double(green.byte) / 255, blue: Double(blue.byte) / 255)
  }

  public var hexValue: UInt32 {
    (UInt32(red.byte) << 16) | (UInt32(green.byte) << 8) | UInt32(blue.byte)
  }

  public var hexString: String {
    String(format: "#%02X%02X%02X", red.byte, green.byte, blue.byte)
  }

  public var description: String { hexString }

  public func mixed(with other: RGB, amount: Double) -> RGB {
    RGB(
      red: red + (other.red - red) * amount,
      green: green + (other.green - green) * amount,
      blue: blue + (other.blue - blue) * amount
    )
  }

  public var relativeLuminance: Double {
    func linear(_ channel: Double) -> Double {
      channel <= 0.04045 ? channel / 12.92 : pow((channel + 0.055) / 1.055, 2.4)
    }
    let unit = clamped
    return 0.2126 * linear(unit.red) + 0.7152 * linear(unit.green) + 0.0722 * linear(unit.blue)
  }

  public func contrast(with other: RGB) -> Double {
    let first = relativeLuminance
    let second = other.relativeLuminance
    return (max(first, second) + 0.05) / (min(first, second) + 0.05)
  }
}

nonisolated extension Double {
  var unitClamped: Double { isFinite ? Swift.min(1, Swift.max(0, self)) : 0 }
  var byte: Int { Int((unitClamped * 255).rounded()) }
}
