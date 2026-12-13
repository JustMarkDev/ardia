import Foundation

public nonisolated enum ShareInput {
  public static let textLimit = 64 * 1024
  public static let rawTextLimit = 1024 * 1024
  public static let providerLimit = 16
  public static let linkLimit = 10
  public static let titleReadLimit = LinkRules.longestTitle * 2
  public static let deadline: Duration = .seconds(3)
  public static let preprocessingKey = "NSExtensionJavaScriptPreprocessingResultsKey"
  public static let refusedSchemes = ["javascript", "file", "data", "blob", "vbscript", "about", "view-source"]

  public enum Loaded: Hashable, Sendable {
    case page(url: String, title: String)
    case url(String)
    case text(String)
  }

  public static func resolve(_ loaded: [Loaded], contextTitle: String, source: ExternalSource, gate: some ExternalLinkGate) -> SharedItem {
    var web: [CheckedLink] = []
    var refused: String?
    var title = ""
    var texts: [String] = []
    func take(_ text: String) {
      if let checked = gate.check(text, source: source) {
        if !web.contains(checked) { web.append(checked) }
      } else if refused == nil {
        refused = scheme(of: text)
      }
    }
    for item in loaded {
      switch item {
      case .page(let url, let pageTitle):
        take(url)
        if title.isEmpty { title = pageTitle }
      case .url(let url):
        take(url)
      case .text(let text):
        texts.append(text)
      }
    }
    if web.isEmpty {
      for text in texts {
        for candidate in links(in: text) where web.count < linkLimit {
          if let checked = gate.check(candidate, source: source), !web.contains(checked) { web.append(checked) }
        }
        if refused == nil { refused = refusedScheme(in: text) }
      }
    }
    if title.isEmpty { title = String(contextTitle.prefix(titleReadLimit)) }
    if title.isEmpty, web.count == 1, let text = texts.first, links(in: text).count <= 1 {
      title = String(text.prefix(titleReadLimit))
        .replacingOccurrences(of: web[0].url, with: "")
    }
    let cleanTitle = LinkRules.title(title)
    switch web.count {
    case 0:
      return SharedItem(content: refused.map { .refused(scheme: $0) } ?? .nothing)
    case 1:
      let shown = cleanTitle == web[0].url || looksLikeLink(cleanTitle) ? "" : cleanTitle
      return SharedItem(content: .page(web[0]), title: shown)
    default:
      return SharedItem(content: .links(Array(web.prefix(linkLimit))))
    }
  }

  public static func links(in text: String) -> [String] {
    let bounded = prefix(text, bytes: textLimit)
    guard let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) else { return [] }
    var found: [String] = []
    for match in detector.matches(in: bounded, range: NSRange(bounded.startIndex..., in: bounded)) {
      guard let url = match.url?.absoluteString, WebLink.clean(url) != nil, !found.contains(url) else { continue }
      found.append(url)
      if found.count >= linkLimit { break }
    }
    return found
  }

  public static func refusedScheme(in text: String) -> String? {
    let trimmed = prefix(text, bytes: textLimit).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    return refusedSchemes.first { trimmed.hasPrefix($0 + ":") }
  }

  static func scheme(of text: String) -> String {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard let colon = trimmed.firstIndex(of: ":") else { return "" }
    let scheme = trimmed[..<colon].lowercased()
    guard scheme.utf8.count <= 32, scheme.unicodeScalars.allSatisfy({ $0.isASCII && ($0.properties.isAlphabetic || "+-.0123456789".unicodeScalars.contains($0)) }) else { return "" }
    return scheme
  }

  static func looksLikeLink(_ text: String) -> Bool {
    let lower = text.lowercased()
    return lower.hasPrefix("http://") || lower.hasPrefix("https://")
  }

  public static func page(from item: Any?) -> Loaded? {
    guard let dictionary = item as? [String: Any],
      let results = dictionary[preprocessingKey] as? [String: Any],
      let url = results["url"] as? String, url.utf8.count <= LinkRules.longestLink
    else { return nil }
    let title = (results["title"] as? String).map { String($0.prefix(titleReadLimit)) } ?? ""
    return .page(url: url, title: title)
  }

  public static func text(from raw: String) -> Loaded? {
    guard !raw.isEmpty, raw.utf8.count <= rawTextLimit else { return nil }
    return .text(prefix(raw, bytes: textLimit))
  }

  public static func prefix(_ text: String, bytes limit: Int) -> String {
    guard text.utf8.count > limit else { return text }
    var end = text.startIndex
    var used = 0
    for index in text.indices {
      let width = text[index].utf8.count
      guard used + width <= limit else { break }
      used += width
      end = text.index(after: index)
    }
    return String(text[..<end])
  }
}
