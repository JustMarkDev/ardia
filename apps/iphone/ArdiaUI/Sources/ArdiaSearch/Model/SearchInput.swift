import Foundation

nonisolated public enum SearchInput {
  public static let longestQuery = 2048
  public static let longestPaste = 32 * 1024
  public static let blockedSchemes: Set<String> = ["javascript", "data", "blob", "file", "vbscript", "view-source"]

  public static func clamp(_ text: String, toUTF8 limit: Int) -> String {
    guard text.utf8.count > limit else { return text }
    var result = ""
    var used = 0
    for character in text {
      let size = character.utf8.count
      if used + size > limit { break }
      result.append(character)
      used += size
    }
    return result
  }

  public static func typed(_ text: String) -> String {
    clamp(text.trimmingCharacters(in: .whitespacesAndNewlines), toUTF8: longestQuery)
  }

  public static func pasted(_ text: String) -> String {
    let capped = clamp(text, toUTF8: longestPaste)
    let lines = capped.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    let joined: String
    if lines.count > 1, lines.allSatisfy({ !$0.contains(" ") }), lines.first.map(looksLikeAddress) == true {
      joined = lines.joined()
    } else {
      joined = lines.joined(separator: " ")
    }
    return clamp(joined, toUTF8: longestQuery)
  }

  public static func isBlocked(_ text: String) -> Bool {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines.union(.controlCharacters))
    let cleaned = String(trimmed.unicodeScalars.filter { !$0.properties.isWhitespace && $0.properties.generalCategory != .format })
    guard let colon = cleaned.firstIndex(of: ":") else { return false }
    let scheme = cleaned[..<colon].lowercased()
    return blockedSchemes.contains(scheme)
  }

  public static let longestSuggestQuery = 256
  static let privateTopLabels: Set<String> = [
    "local", "localhost", "localdomain", "internal", "intranet", "lan", "home", "corp", "private", "arpa", "test", "invalid", "onion",
  ]

  public static func suggestable(_ text: String, isAddress: Bool) -> String? {
    var query = text.trimmingCharacters(in: .whitespacesAndNewlines)
    if query.hasPrefix("?") { query = String(query.dropFirst()).trimmingCharacters(in: .whitespacesAndNewlines) }
    guard !query.isEmpty, query.count <= longestSuggestQuery, !isBlocked(query), !namesBang(query) else { return nil }
    if isAddress, !isPublicAddress(query) { return nil }
    return query
  }

  static func namesBang(_ text: String) -> Bool {
    text.hasPrefix("!") || text.contains(" !")
  }

  static func isPublicAddress(_ text: String) -> Bool {
    guard !text.contains(where: { $0.isWhitespace || ":@?#=%\\[]".contains($0) }) else { return false }
    let host = text.prefix { $0 != "/" }.lowercased()
    let labels = host.split(separator: ".", omittingEmptySubsequences: false)
    guard labels.count >= 2, labels.allSatisfy({ !$0.isEmpty }), let top = labels.last else { return false }
    guard top.contains(where: \.isLetter), !privateTopLabels.contains(String(top)) else { return false }
    return true
  }

  static func looksLikeAddress(_ text: String) -> Bool {
    text.contains("://") || (text.contains(".") && !text.contains(" "))
  }
}
