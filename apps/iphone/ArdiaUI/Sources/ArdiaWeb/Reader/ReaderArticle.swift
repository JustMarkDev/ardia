import Foundation

nonisolated public enum ReaderPhase: Hashable, Sendable {
  case loading
  case article(ReaderArticle)
  case notFound
}

nonisolated public struct ReaderArticle: Hashable, Sendable {
  public enum Block: Hashable, Sendable {
    case heading(String, level: Int)
    case paragraph(String)
    case quote(String)
    case listItem(String, ordered: Bool)
    case code(String)
    case image(URL, caption: String)
  }

  public static let longestBlocks = 2000
  public static let longestText = 400_000
  public static let longestLine = 20_000
  public static let wordsPerMinute = 230
  public static let minimumWords = 120

  public var title: String
  public var byline: String
  public var site: String
  public var leadImage: URL?
  public var blocks: [Block]

  public init(title: String, byline: String, site: String, leadImage: URL?, blocks: [Block]) {
    self.title = title
    self.byline = byline
    self.site = site
    self.leadImage = leadImage
    self.blocks = blocks
  }

  public var wordCount: Int {
    blocks.reduce(0) { total, block in
      switch block {
      case .heading(let text, _), .paragraph(let text), .quote(let text), .listItem(let text, _), .code(let text):
        total + text.split(whereSeparator: \.isWhitespace).count
      case .image:
        total
      }
    }
  }

  public var minutes: Int { max(1, Int((Double(wordCount) / Double(Self.wordsPerMinute)).rounded())) }

  public var source: String {
    [site, byline].filter { !$0.isEmpty }.joined(separator: " · ")
  }

  public var plainText: String {
    blocks.compactMap { block in
      switch block {
      case .heading(let text, _), .paragraph(let text), .quote(let text), .listItem(let text, _), .code(let text): text
      case .image: nil
      }
    }.joined(separator: "\n")
  }

  public static func parse(_ body: Any?, pageURL: URL?, allowsImages: Bool) -> ReaderArticle? {
    guard let fields = body as? [String: Any], fields.count <= 16, let rawBlocks = fields["blocks"] as? [Any] else { return nil }
    var budget = longestText
    var blocks: [Block] = []
    for raw in rawBlocks.prefix(longestBlocks) {
      guard budget > 0, let entry = raw as? [String: Any], let kind = entry["k"] as? String else { continue }
      if kind == "img" {
        guard allowsImages, let url = imageURL(entry["src"], base: pageURL) else { continue }
        blocks.append(.image(url, caption: clean(entry["t"], limit: 300)))
        continue
      }
      let text = clean(entry["t"], limit: min(longestLine, budget), keepsLines: kind == "pre")
      guard !text.isEmpty else { continue }
      budget -= text.count
      switch kind {
      case "h1", "h2", "h3", "h4", "h5", "h6":
        blocks.append(.heading(text, level: Int(kind.dropFirst()) ?? 2))
      case "p": blocks.append(.paragraph(text))
      case "q": blocks.append(.quote(text))
      case "li": blocks.append(.listItem(text, ordered: false))
      case "oli": blocks.append(.listItem(text, ordered: true))
      case "pre": blocks.append(.code(text))
      default: continue
      }
    }
    var title = clean(fields["title"], limit: 300)
    if case .heading(let first, _) = blocks.first, title.isEmpty || Self.heading(first, repeats: title) {
      title = first
      blocks.removeFirst()
    }
    let article = ReaderArticle(
      title: title,
      byline: clean(fields["byline"], limit: 120),
      site: clean(fields["site"], limit: 120).isEmpty ? (pageURL?.host(percentEncoded: false) ?? "") : clean(fields["site"], limit: 120),
      leadImage: allowsImages ? imageURL(fields["lead"], base: pageURL) : nil,
      blocks: blocks
    )
    return article.wordCount >= minimumWords ? article : nil
  }

  static let titleSeparators = [" - ", " | ", " \u{2013} ", " \u{2014} ", " \u{00B7} ", ": "]

  static func heading(_ heading: String, repeats title: String) -> Bool {
    let heading = heading.lowercased()
    let title = title.lowercased()
    guard !heading.isEmpty else { return false }
    if heading == title { return true }
    return titleSeparators.contains { separator in
      title.hasPrefix(heading + separator) || title.hasSuffix(separator + heading)
    }
  }

  static func imageURL(_ value: Any?, base: URL?) -> URL? {
    guard let text = value as? String, text.utf8.count <= 2048, let url = URL(string: text, relativeTo: base)?.absoluteURL,
      url.scheme?.lowercased() == "https", url.host() != nil
    else { return nil }
    return url
  }

  static func clean(_ value: Any?, limit: Int, keepsLines: Bool = false) -> String {
    guard let text = value as? String, limit > 0 else { return "" }
    var scalars = String.UnicodeScalarView()
    var count = 0
    var lastWasSpace = true
    for scalar in text.unicodeScalars {
      if count >= limit { break }
      if scalar == "\n", keepsLines {
        scalars.append(scalar)
        count += 1
        lastWasSpace = true
        continue
      }
      let category = scalar.properties.generalCategory
      if [.control, .format, .lineSeparator, .paragraphSeparator, .privateUse, .surrogate, .unassigned].contains(category) || scalar.properties.isWhitespace {
        if !lastWasSpace || keepsLines {
          scalars.append(" ")
          count += 1
          lastWasSpace = true
        }
        continue
      }
      scalars.append(scalar)
      count += 1
      lastWasSpace = false
    }
    return String(scalars).trimmingCharacters(in: .whitespaces)
  }
}
