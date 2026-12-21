import CryptoKit
import Foundation
import Security

public nonisolated struct LinkKey: Hashable, Sendable {
  public static let byteCount = 32
  public static let hexLength = byteCount * 2
  public static let signatureName = "sig"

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

  public func signature(host: String?, path: String, items: [URLQueryItem]) -> String {
    let code = HMAC<SHA256>.authenticationCode(for: Self.payload(host: host, path: path, items: items), using: symmetricKey)
    return Data(code).map { String(format: "%02x", $0) }.joined()
  }

  public func signs(_ components: URLComponents) -> Bool {
    let items = components.percentEncodedQueryItems ?? []
    let given = items.filter { $0.name == Self.signatureName }
    guard given.count == 1, let value = given[0].value, let code = Self.bytes(hex: value), code.count == SHA256.byteCount else { return false }
    let payload = Self.payload(host: components.host, path: components.percentEncodedPath, items: items.filter { $0.name != Self.signatureName })
    return HMAC<SHA256>.isValidAuthenticationCode(code, authenticating: payload, using: symmetricKey)
  }

  public func signs(_ url: URL) -> Bool {
    guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return false }
    return signs(components)
  }

  private var symmetricKey: SymmetricKey {
    SymmetricKey(data: Self.bytes(hex: hex) ?? [])
  }

  static func payload(host: String?, path: String, items: [URLQueryItem]) -> Data {
    let query = items.map { item in item.value.map { "\(item.name)=\($0)" } ?? item.name }.joined(separator: "&")
    return Data(["ardia-link-1", (host ?? "").lowercased(), path, query].joined(separator: "\n").utf8)
  }

  static func bytes(hex: String) -> [UInt8]? {
    let digits = Array(hex.utf8)
    guard digits.count.isMultiple(of: 2), digits.allSatisfy(isHexDigit) else { return nil }
    return stride(from: 0, to: digits.count, by: 2).map { index in
      UInt8(nibble(digits[index]) << 4 | nibble(digits[index + 1]))
    }
  }

  private static func nibble(_ digit: UInt8) -> UInt8 {
    switch digit {
    case 0x30...0x39: digit - 0x30
    case 0x41...0x46: digit - 0x41 + 10
    default: digit - 0x61 + 10
    }
  }

  private static func isHexDigit(_ byte: UInt8) -> Bool {
    (0x30...0x39).contains(byte) || (0x41...0x46).contains(byte) || (0x61...0x66).contains(byte)
  }
}
