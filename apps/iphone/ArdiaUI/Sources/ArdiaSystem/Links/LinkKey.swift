import Foundation
import Security

public nonisolated struct LinkKey: Hashable, Sendable {
  public static let byteCount = 32
  public static let hexLength = byteCount * 2

  public let hex: String

  public init?(hex: String) {
    guard hex.utf8.count == Self.hexLength, hex.utf8.allSatisfy(Self.isHexDigit) else { return nil }
    self.hex = hex.lowercased()
  }

  public static func generate() -> LinkKey? {
    var bytes = [UInt8](repeating: 0, count: byteCount)
    let status = bytes.withUnsafeMutableBytes { buffer in
      guard let base = buffer.baseAddress else { return errSecAllocate }
      return SecRandomCopyBytes(kSecRandomDefault, byteCount, base)
    }
    guard status == errSecSuccess else { return nil }
    return LinkKey(hex: bytes.map { String(format: "%02x", $0) }.joined())
  }

  public func matches(_ candidate: String) -> Bool {
    Self.constantTimeEqual(Array(candidate.lowercased().utf8), Array(hex.utf8))
  }

  public func signs(_ url: URL) -> Bool {
    guard let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems else { return false }
    let given = items.filter { $0.name == SystemLink.keyName }
    guard given.count == 1, let value = given[0].value else { return false }
    return matches(value)
  }

  static func constantTimeEqual(_ left: [UInt8], _ right: [UInt8]) -> Bool {
    guard left.count == right.count else { return false }
    var difference: UInt8 = 0
    for index in right.indices { difference |= left[index] ^ right[index] }
    return difference == 0
  }

  private static func isHexDigit(_ byte: UInt8) -> Bool {
    (0x30...0x39).contains(byte) || (0x41...0x46).contains(byte) || (0x61...0x66).contains(byte)
  }
}
