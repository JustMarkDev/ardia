import Foundation

nonisolated enum SystemText {
  static func identifier(_ text: String, limit: Int = LinkRules.longestID) -> String? {
    guard !text.isEmpty, text.utf8.count <= limit,
      text.unicodeScalars.allSatisfy({ $0.isASCII && $0.value > 0x20 && $0.value < 0x7F && $0 != "/" && $0 != "\\" })
    else { return nil }
    return text
  }

  static func color(_ text: String) -> String? {
    if text.utf8.count == 7, text.hasPrefix("#"), UInt32(text.dropFirst(), radix: 16) != nil { return text.uppercased() }
    let lower = text.lowercased()
    guard (1...16).contains(lower.utf8.count), lower.unicodeScalars.allSatisfy({ $0.isASCII && $0.properties.isAlphabetic }) else { return nil }
    return lower
  }

  static func unique<T: Hashable>(_ values: [T]) -> [T] {
    var seen = Set<T>()
    return values.filter { seen.insert($0).inserted }
  }
}
