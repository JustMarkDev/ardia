import ArdiaShell
import Foundation

nonisolated public enum PasteOffer: Hashable, Sendable {
  case link
  case text
}

nonisolated public struct SearchRow: Hashable, Sendable, Identifiable {
  public enum Kind: Hashable, Sendable {
    case query(text: String, url: String, bangEngine: String?, remembered: Bool)
    case page(url: String, title: String, tabID: String?)
    case macTab(url: String, title: String, device: String)
    case calculator(expression: String, value: String)
    case paste(PasteOffer)
    case browseForMe(text: String)
    case settings(SettingsSearchResult)
    case currentPage(url: String, title: String)
  }

  public let id: String
  public let kind: Kind

  public init(id: String, kind: Kind) {
    self.id = id
    self.kind = kind
  }

  public var title: String {
    switch kind {
    case .query(let text, _, _, _): text
    case .page(let url, let title, _), .macTab(let url, let title, _), .currentPage(let url, let title):
      title.isEmpty ? Self.host(of: url) : title
    case .calculator(_, let value): "= " + value
    case .paste: "Paste and Go"
    case .browseForMe: "Browse for Me"
    case .settings(let result): result.title
    }
  }

  public var detail: String? {
    switch kind {
    case .query(_, _, let engine, _): engine.map { "Search " + $0 }
    case .page(_, _, let tabID): tabID == nil ? nil : "Switch to Tab"
    case .calculator(let expression, _): expression
    case .paste(.link): "Link You Copied"
    case .paste(.text): "Text You Copied"
    case .browseForMe(let text): text
    case .settings(let result): result.path
    case .macTab, .currentPage: nil
    }
  }

  public var symbol: String? {
    switch kind {
    case .query(_, _, _, let remembered): remembered ? "clock.arrow.circlepath" : "magnifyingglass"
    case .calculator: "equal.circle.fill"
    case .paste(.link): "link"
    case .paste(.text): "doc.on.doc"
    case .browseForMe: "sparkle.magnifyingglass"
    case .settings(let result): result.systemImage
    case .page, .macTab, .currentPage: nil
    }
  }

  public var pageURL: String? {
    switch kind {
    case .page(let url, _, _), .macTab(let url, _, _), .currentPage(let url, _): url
    case .query, .calculator, .paste, .browseForMe, .settings: nil
    }
  }

  public var queryText: String? {
    if case .query(let text, _, _, _) = kind { return text }
    return nil
  }

  public var isRememberedSearch: Bool {
    if case .query(_, _, _, true) = kind { return true }
    return false
  }

  public func typedPrefixLength(for typed: String) -> Int? {
    guard case .query(let text, _, _, _) = kind else { return nil }
    let typedTrimmed = typed.trimmingCharacters(in: .whitespaces)
    guard !typedTrimmed.isEmpty, text.count > typedTrimmed.count,
      text.lowercased().hasPrefix(typedTrimmed.lowercased())
    else { return nil }
    return typedTrimmed.count
  }

  static func host(of url: String) -> String {
    guard let host = URLComponents(string: url)?.host else { return url }
    return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
  }
}
