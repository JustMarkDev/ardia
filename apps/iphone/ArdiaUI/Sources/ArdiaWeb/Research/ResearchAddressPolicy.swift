import Foundation

nonisolated public enum ResearchAddressPolicy {
  static let localSuffixes = ["localhost", "local", "internal", "lan", "home", "home.arpa", "localdomain", "intranet", "corp", "private"]

  public static func allows(_ url: URL) -> Bool {
    guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else { return false }
    let defaultPort = scheme == "https" ? 443 : 80
    if let port = url.port, port != defaultPort { return false }
    guard url.user == nil, url.password == nil, let host = url.host(percentEncoded: false) else { return false }
    return allowsHost(host)
  }

  public static func allowsHost(_ rawHost: String) -> Bool {
    let host = bare(rawHost)
    guard !host.isEmpty else { return false }
    if let address = literalAddress(host) { return isPublic(address) }
    if host.contains(":") || host.contains("%") || endsInNumber(host) { return false }
    guard host.contains(".") else { return false }
    return !localSuffixes.contains { host == $0 || host.hasSuffix("." + $0) }
  }

  public static func literalAddress(_ rawHost: String) -> [UInt8]? {
    let host = bare(rawHost)
    if host.contains(":") {
      let address = host.split(separator: "%", maxSplits: 1).first.map(String.init) ?? host
      guard address.allSatisfy({ $0.isHexDigit || $0 == ":" || $0 == "." }) else { return nil }
      var storage = in6_addr()
      guard inet_pton(AF_INET6, address, &storage) == 1 else { return nil }
      return withUnsafeBytes(of: storage) { Array($0) }
    }
    return ipv4(host)
  }

  public static func isPublic(_ address: [UInt8]) -> Bool {
    switch address.count {
    case 4: isPublicV4(address)
    case 16: isPublicV6(address)
    default: false
    }
  }

  private static func bare(_ host: String) -> String {
    var host = host.lowercased()
    if host.hasPrefix("["), host.hasSuffix("]") { host = String(host.dropFirst().dropLast()) }
    while host.hasSuffix(".") { host.removeLast() }
    return host
  }

  private static func endsInNumber(_ host: String) -> Bool {
    guard let last = host.split(separator: ".", omittingEmptySubsequences: false).last, !last.isEmpty else { return false }
    if last.allSatisfy(\.isASCIIDigit) { return true }
    return last.hasPrefix("0x") && last.dropFirst(2).allSatisfy(\.isHexDigit)
  }

  private static func ipv4(_ host: String) -> [UInt8]? {
    guard endsInNumber(host) else { return nil }
    let parts = host.split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count <= 4, !parts.contains(where: \.isEmpty) else { return nil }
    var numbers: [UInt64] = []
    for part in parts {
      guard let number = ipv4Number(part) else { return nil }
      numbers.append(number)
    }
    guard !numbers.dropLast().contains(where: { $0 > 255 }), let last = numbers.last, last < UInt64(1) << (8 * UInt64(5 - numbers.count)) else { return nil }
    var value = last
    for (index, number) in numbers.dropLast().enumerated() { value += number << (8 * UInt64(3 - index)) }
    return [UInt8(value >> 24 & 0xff), UInt8(value >> 16 & 0xff), UInt8(value >> 8 & 0xff), UInt8(value & 0xff)]
  }

  private static func ipv4Number(_ part: Substring) -> UInt64? {
    let digits: Substring
    let radix: Int
    if part.hasPrefix("0x") {
      digits = part.dropFirst(2)
      radix = 16
    } else if part.count > 1, part.hasPrefix("0") {
      digits = part.dropFirst()
      radix = 8
    } else {
      digits = part
      radix = 10
    }
    if digits.isEmpty { return radix == 16 ? 0 : nil }
    guard digits.count <= 12 else { return nil }
    return UInt64(digits, radix: radix)
  }

  private static func isPublicV4(_ address: [UInt8]) -> Bool {
    let (a, b, c) = (address[0], address[1], address[2])
    switch (a, b, c) {
    case (0, _, _), (10, _, _), (127, _, _): return false
    case (100, 64...127, _): return false
    case (169, 254, _): return false
    case (172, 16...31, _): return false
    case (192, 168, _): return false
    case (192, 0, 0): return address[3] == 9 || address[3] == 10
    case (192, 0, 2): return false
    case (192, 88, 99): return false
    case (198, 18...19, _): return false
    case (198, 51, 100), (203, 0, 113): return false
    case (224..., _, _): return false
    default: return true
    }
  }

  private static func isPublicV6(_ address: [UInt8]) -> Bool {
    let leadingZeros = address[0..<10].allSatisfy { $0 == 0 }
    let embedded = { (from: Int) in Array(address[from..<(from + 4)]) }
    if leadingZeros, address[10] == 0xff, address[11] == 0xff { return isPublicV4(embedded(12)) }
    if address[0...3] == [0x00, 0x64, 0xff, 0x9b] {
      return address[4..<12].allSatisfy { $0 == 0 } ? isPublicV4(embedded(12)) : false
    }
    guard address[0] & 0xe0 == 0x20 else { return false }
    if address[0] == 0x20, address[1] == 0x02 { return isPublicV4(embedded(2)) }
    if address[0] == 0x20, address[1] == 0x01, address[2] & 0xfe == 0x00 {
      if address[2] == 0x00, address[3] == 0x03 { return true }
      if address[2] == 0x00, address[3] == 0x04, address[4] == 0x01, address[5] == 0x12 { return true }
      if address[2] == 0x00, address[3] == 0x01, address[4..<15].allSatisfy({ $0 == 0 }), (1...3).contains(address[15]) { return true }
      return false
    }
    if address[0...3] == [0x20, 0x01, 0x0d, 0xb8] { return false }
    if address[0] == 0x3f, address[1] == 0xff, address[2] & 0xf0 == 0x00 { return false }
    return true
  }
}

nonisolated extension Character {
  fileprivate var isASCIIDigit: Bool { ("0"..."9").contains(self) }
}
