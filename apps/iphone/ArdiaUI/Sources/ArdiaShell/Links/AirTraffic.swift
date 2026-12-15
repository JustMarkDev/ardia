import Foundation

nonisolated public enum AirTrafficCondition: Hashable, Sendable, Codable {
  case anyLink
  case site(host: String)
  case pattern(pattern: String)
  case contains(text: String)
  case equals(text: String)

  nonisolated public enum Kind: String, Hashable, Sendable, CaseIterable, Identifiable {
    case anyLink
    case site
    case pattern
    case contains
    case equals

    public var id: String { rawValue }

    public var title: String {
      switch self {
      case .anyLink: String(localized: "Any Link")
      case .site: String(localized: "Site Is")
      case .pattern: String(localized: "URL Matches Pattern")
      case .contains: String(localized: "URL Contains")
      case .equals: String(localized: "URL Is")
      }
    }

    public var placeholder: String {
      switch self {
      case .anyLink: ""
      case .site: "example.com"
      case .pattern: "*://*.example.com/*"
      case .contains: "example"
      case .equals: "example.com/docs"
      }
    }

    public var takesText: Bool { self != .anyLink }
  }

  public init(kind: Kind, text: String) {
    switch kind {
    case .anyLink: self = .anyLink
    case .site: self = .site(host: text)
    case .pattern: self = .pattern(pattern: text)
    case .contains: self = .contains(text: text)
    case .equals: self = .equals(text: text)
    }
  }

  public var kind: Kind {
    switch self {
    case .anyLink: .anyLink
    case .site: .site
    case .pattern: .pattern
    case .contains: .contains
    case .equals: .equals
    }
  }

  public var text: String {
    switch self {
    case .anyLink: ""
    case .site(let host): host
    case .pattern(let pattern): pattern
    case .contains(let text), .equals(let text): text
    }
  }

  public var summary: String {
    switch self {
    case .anyLink: String(localized: "Any link")
    case .site(let host): String(localized: "Site is \(host)")
    case .pattern(let pattern): String(localized: "Matches \(pattern)")
    case .contains(let text): String(localized: "Contains “\(text)”")
    case .equals(let text): String(localized: "Is \(text)")
    }
  }
}

nonisolated public enum AirTrafficTarget: Hashable, Sendable, Codable {
  case space(id: String)
  case incognito

  public var spaceId: String? {
    if case .space(let id) = self { return id }
    return nil
  }

  public var isIncognito: Bool { self == .incognito }
}

nonisolated public struct AirTrafficRule: Identifiable, Hashable, Sendable, Codable {
  public var id: String
  public var enabled: Bool
  public var condition: AirTrafficCondition
  public var target: AirTrafficTarget

  public init(id: String = UUID().uuidString.lowercased(), enabled: Bool = true, condition: AirTrafficCondition, target: AirTrafficTarget) {
    self.id = id
    self.enabled = enabled
    self.condition = condition
    self.target = target
  }
}

public nonisolated protocol AirTrafficMatching: Sendable {
  func firstMatch(in rules: [AirTrafficRule], href: String) -> String?
  func problem(with condition: AirTrafficCondition) -> String?
}

public nonisolated struct SimpleAirTrafficMatcher: AirTrafficMatching {
  public init() {}

  public func firstMatch(in rules: [AirTrafficRule], href: String) -> String? {
    guard let page = Self.webPage(href) else { return nil }
    let found = rules.prefix(AirTrafficStore.mostRules).first { $0.enabled && problem(with: $0.condition) == nil && Self.matches($0.condition, page: page) }
    return found?.id
  }

  public func problem(with condition: AirTrafficCondition) -> String? {
    let text = condition.text.trimmingCharacters(in: .whitespacesAndNewlines)
    switch condition {
    case .anyLink:
      return nil
    case .site:
      let valid = !text.isEmpty && text == text.lowercased() && !text.contains(where: { "/*%@: ?#".contains($0) }) && text.contains(".")
      return valid ? nil : String(localized: "type a site like example.com")
    case .pattern:
      return text.isEmpty ? String(localized: "type a pattern like *://*.example.com/*") : nil
    case .contains, .equals:
      if text.allSatisfy({ $0.isWhitespace || "/?#.:;,&=".contains($0) }) {
        return String(localized: "it matches every link; pick Any link for that")
      }
      return text.utf8.count > 2048 ? String(localized: "keep it under 2048 characters") : nil
    }
  }

  nonisolated struct Page {
    let url: String
    let host: String
    let address: String
  }

  static func webPage(_ href: String) -> Page? {
    guard let components = URLComponents(string: href), let scheme = components.scheme?.lowercased(), scheme == "http" || scheme == "https",
      let host = components.host?.lowercased(), !host.isEmpty
    else { return nil }
    return Page(url: href.lowercased(), host: host, address: address(href))
  }

  static func address(_ text: String) -> String {
    var lower = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    if let range = lower.range(of: "://") { lower = String(lower[range.upperBound...]) }
    if lower.hasPrefix("www.") { lower = String(lower.dropFirst(4)) }
    if let cut = lower.firstIndex(where: { $0 == "?" || $0 == "#" }) { lower = String(lower[..<cut]) }
    while lower.hasSuffix("/") { lower.removeLast() }
    return lower
  }

  static func matches(_ condition: AirTrafficCondition, page: Page) -> Bool {
    switch condition {
    case .anyLink:
      return true
    case .site(let host):
      return page.host == host || page.host.hasSuffix("." + host)
    case .pattern(let pattern):
      return glob(pattern.lowercased(), matches: page.url)
    case .contains(let text):
      return page.url.contains(text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
    case .equals(let text):
      return page.address == address(text)
    }
  }

  static func glob(_ glob: String, matches text: String) -> Bool {
    let pieces = glob.split(separator: "*", omittingEmptySubsequences: false).map(String.init)
    guard pieces.count > 1 else { return glob == text }
    guard let first = pieces.first, let last = pieces.last, text.hasPrefix(first), text.hasSuffix(last), text.count >= first.count + last.count else {
      return false
    }
    var rest = text.dropFirst(first.count).dropLast(last.count)
    for piece in pieces.dropFirst().dropLast() where !piece.isEmpty {
      guard let range = rest.range(of: piece) else { return false }
      rest = rest[range.upperBound...]
    }
    return true
  }
}
