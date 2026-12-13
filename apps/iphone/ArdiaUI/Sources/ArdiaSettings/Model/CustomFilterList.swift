import CryptoKit
import Foundation

nonisolated public enum FilterListRefusal: Error, Hashable, Sendable {
  case invalidAddress
  case alreadyAdded
  case tooMany
  case tooLarge
  case notAFilterList
  case offline
  case timedOut
  case cannotFindHost
  case unreachable
  case couldNotSave

  public var message: String {
    switch self {
    case .invalidAddress: String(localized: "Enter an address that starts with https://.")
    case .alreadyAdded: String(localized: "This list is already in your lists.")
    case .tooMany: String(localized: "Remove a list you added before adding another.")
    case .tooLarge: String(localized: "This list is too large for Ardia to use.")
    case .notAFilterList: String(localized: "This doesn’t look like a filter list. Check the address and try again.")
    case .offline: String(localized: "Your iPhone isn’t connected to the internet.")
    case .timedOut: String(localized: "The server took too long to respond. Try again later.")
    case .cannotFindHost: String(localized: "The server can’t be found. Check the address and try again.")
    case .unreachable: String(localized: "This list couldn’t be downloaded. Try again later.")
    case .couldNotSave: String(localized: "Couldn’t add that list.")
    }
  }
}

nonisolated public enum CustomFilterList {
  public static let idPrefix = "custom-"
  public static let largestText = 16 * 1024 * 1024
  public static let mostLists = 32
  public static let longestAddress = 2048
  static let sniffedPrefix = 200_000

  public static func address(_ text: String) -> Result<URL, FilterListRefusal> {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty, trimmed.utf8.count <= longestAddress, !trimmed.contains(where: \.isWhitespace),
      let components = URLComponents(string: trimmed), components.scheme?.lowercased() == "https",
      components.user == nil, components.password == nil,
      let host = components.host?.lowercased(), host.contains("."), !host.hasPrefix("."), !host.hasSuffix("."),
      host.unicodeScalars.allSatisfy({ $0.isASCII && (CharacterSet.alphanumerics.contains($0) || $0 == "-" || $0 == ".") }),
      let url = components.url
    else { return .failure(.invalidAddress) }
    return .success(url)
  }

  public static func id(for url: URL) -> String {
    idPrefix + SHA256.hash(data: Data(url.absoluteString.utf8)).prefix(6).map { String(format: "%02x", $0) }.joined()
  }

  public static func isCustom(_ id: String) -> Bool { id.hasPrefix(idPrefix) }

  public static func text(from data: Data) -> String? {
    guard data.count <= largestText else { return nil }
    return String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1)
  }

  public static func looksLikeFilterList(_ text: String) -> Bool {
    let head = text.prefix(sniffedPrefix)
    if head.contains("[Adblock") || head.contains("! Title:") { return true }
    if head.range(of: "<html", options: .caseInsensitive) != nil || head.range(of: "<!doctype", options: .caseInsensitive) != nil { return false }
    var rules = 0
    head.enumerateLines { line, stop in
      if line.hasPrefix("||") || line.contains("##") || line.hasPrefix("@@") || line.hasPrefix("0.0.0.0 ") || line.hasPrefix("127.0.0.1 ") { rules += 1 }
      if rules >= 3 { stop = true }
    }
    return rules >= 1
  }

  public static func title(in text: String, fallback url: URL) -> String {
    var found: String?
    text.prefix(4000).enumerateLines { line, stop in
      if line.hasPrefix("! Title:") {
        found = line.dropFirst("! Title:".count).trimmingCharacters(in: .whitespaces)
        stop = true
      }
    }
    let cleaned = found.map { String($0.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) && !Self.bidi.contains($0.value) }.prefix(80)) }
    if let cleaned, !cleaned.trimmingCharacters(in: .whitespaces).isEmpty { return cleaned }
    return url.host() ?? url.absoluteString
  }

  public static func refusal(for error: any Error) -> FilterListRefusal {
    if let refusal = error as? FilterListRefusal { return refusal }
    switch (error as? URLError)?.code {
    case .notConnectedToInternet?, .networkConnectionLost?, .dataNotAllowed?: return .offline
    case .timedOut?: return .timedOut
    case .cannotFindHost?, .dnsLookupFailed?: return .cannotFindHost
    case .dataLengthExceedsMaximum?: return .tooLarge
    default: return .unreachable
    }
  }

  static let bidi: Set<UInt32> = [0x061C, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x2066, 0x2067, 0x2068, 0x2069]
}
