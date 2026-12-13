import Foundation

public nonisolated enum IntentInput {
  public static func searchQuery(_ raw: String?) -> String? {
    guard let raw else { return nil }
    let flat = LinkRules.flatQuery(raw)
    return flat.isEmpty ? nil : flat
  }

  public static func webURL(_ url: URL) throws(IntentFailure) -> String {
    let text = url.absoluteString
    guard text.utf8.count <= LinkRules.longestLink, let clean = WebLink.clean(text) else { throw .notWebPage }
    return clean
  }

  public static func tabID(_ id: String) -> String? {
    LinkRules.isCleanID(id) ? id.lowercased() : nil
  }

  public static func bookmarkID(_ id: String) -> String? {
    guard !id.isEmpty, id.utf8.count <= LinkRules.longestID,
      id.unicodeScalars.allSatisfy({ $0.isASCII && $0.value > 0x20 && $0.value < 0x7F })
    else { return nil }
    return id
  }

  public static let longestFindPhrase = 200

  public static func findPhrase(_ raw: String) -> String? {
    let flat = LinkRules.label(LinkRules.flatQuery(raw), limit: longestFindPhrase)
    return flat.isEmpty ? nil : flat
  }

  public static func bookmarkName(_ raw: String?) -> String? {
    guard let raw else { return nil }
    let name = LinkRules.title(raw)
    return name.isEmpty ? nil : name
  }

  public static func spaceID(_ id: String) -> String? {
    guard !id.isEmpty, id.utf8.count <= LinkRules.longestID,
      id.unicodeScalars.allSatisfy({ $0.isASCII && ($0.properties.isAlphabetic || ("0"..."9").contains($0) || $0 == "-" || $0 == "_") })
    else { return nil }
    return id
  }

  public static func downloadID(_ text: String) -> UUID? {
    guard text.utf8.count == 36 else { return nil }
    return UUID(uuidString: text)
  }
}
