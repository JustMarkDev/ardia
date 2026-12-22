import Foundation
import Synchronization

public nonisolated final class PreviewOmnibox: OmniboxServices {
  public static let shared = PreviewOmnibox()

  private struct Page {
    var url: String
    var title: String
  }

  private let pages: [Page] = [
    Page(url: "https://github.com/", title: "GitHub"),
    Page(url: "https://www.swift.org/blog/", title: "Blog | Swift.org"),
    Page(url: "https://developer.apple.com/documentation/swiftui", title: "SwiftUI | Apple Developer Documentation"),
    Page(url: "https://www.wikipedia.org/", title: "Wikipedia"),
    Page(url: "https://news.ycombinator.com/", title: "Hacker News"),
    Page(url: "https://www.weather.com/", title: "Weather"),
  ]

  private let queries = [
    "swift concurrency", "swift testing", "swiftui glass effect", "sintra palace tickets",
    "weather lisbon", "what is liquid glass", "wikipedia", "pastéis de nata recipe",
  ]

  private let recent: Mutex<[String]>
  public let remoteSuggestionsEnabled: Bool

  public init(recent: [String] = ["swift concurrency", "pastéis de nata recipe", "best time to visit sintra"], remoteSuggestionsEnabled: Bool = false) {
    self.recent = Mutex(recent)
    self.remoteSuggestionsEnabled = remoteSuggestionsEnabled
  }

  public func classify(_ text: String) -> OmniboxInput {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    if let validated = try? PreviewUrlGate.validate(trimmed, source: .typed), validated.kind == .web {
      return .url(validated.url)
    }
    if PreviewUrlGate.scheme(of: trimmed).map(PreviewUrlGate.blockedTopLevel.contains) == true {
      return .url(trimmed)
    }
    return .search(trimmed)
  }

  public func resolve(_ text: String) -> String {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    if trimmed.hasPrefix("?") {
      let query = String(trimmed.dropFirst()).trimmingCharacters(in: .whitespaces)
      return query.isEmpty ? "" : searchUrl(query)
    }
    return switch classify(text) {
    case .url(let url): url
    case .search(let query): searchUrl(query)
    }
  }

  public func currentEngine() -> OmniboxEngine {
    OmniboxEngine(id: "google", name: "Google")
  }

  public func remoteRequest(_ query: String) -> String? {
    remoteSuggestionsEnabled ? "https://suggest.example/complete?q=" + (query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "") : nil
  }

  public func remoteAnswered(_ request: String, status: Int) {}

  public func parseRemote(_ body: Data) -> OmniboxRemote {
    guard body.count <= 256 * 1024,
      let array = try? JSONSerialization.jsonObject(with: body) as? [Any],
      array.count > 1, let list = array[1] as? [String]
    else { return .none }
    return OmniboxRemote(queries: Array(list.prefix(20)))
  }

  public func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult {
    if Task.isCancelled { throw .cancelled }
    let typed = query.trimmingCharacters(in: .whitespaces).lowercased()
    guard !typed.isEmpty else { return .empty }
    var items: [OmniboxSuggestion] = []
    var completion = ""
    if let value = Self.calculate(typed) {
      items.append(.calc(key: "calc:" + typed, expression: typed, value: value, url: searchUrl(typed)))
    }
    let hostMatch = pages.first { page in
      let host = URLComponents(string: page.url)?.host?.replacingOccurrences(of: "www.", with: "") ?? ""
      return host.hasPrefix(typed) && host.count > typed.count
    }
    if let hostMatch, let host = URLComponents(string: hostMatch.url)?.host?.replacingOccurrences(of: "www.", with: "") {
      if !options.preventInline, !query.hasSuffix(" ") { completion = String(host.dropFirst(typed.count)) }
      items.append(.page(key: "page:" + hostMatch.url, url: hostMatch.url, title: hostMatch.title, favicon: nil, tabId: nil))
    }
    if case .url(let url) = classify(query), hostMatch == nil {
      items.append(.page(key: "page:" + url, url: url, title: url, favicon: nil, tabId: nil))
    } else {
      items.append(.search(key: "search:" + typed, query: query, url: searchUrl(query), engine: "Google", suggested: false, bang: false))
    }
    let known = queries.filter { $0.hasPrefix(typed) && $0 != typed }
    let remote = options.remote.queries.filter { $0.lowercased() != typed }
    for suggestion in (remote + known) where !items.contains(where: { $0.key == "search:" + suggestion }) {
      items.append(.search(key: "search:" + suggestion, query: suggestion, url: searchUrl(suggestion), engine: "Google", suggested: true, bang: false))
    }
    for page in pages where page.url != hostMatch?.url && page.title.lowercased().contains(typed) {
      items.append(.page(key: "page:" + page.url, url: page.url, title: page.title, favicon: nil, tabId: nil))
    }
    return OmniboxResult(items: Array(items.prefix(Int(options.limit))), completion: completion)
  }

  public func idle(limit: Int) async -> OmniboxIdle {
    let searches = recent.withLock { $0 }
    return OmniboxIdle(
      recentSearches: Array(searches.prefix(limit)),
      macTabs: [
        OmniboxMacTab(url: "https://www.swift.org/blog/", title: "Blog | Swift.org", device: "Luke’s MacBook Pro"),
        OmniboxMacTab(url: "https://developer.apple.com/documentation/swiftui", title: "SwiftUI | Apple Developer Documentation", device: "Luke’s MacBook Pro"),
      ],
      pins: [
        OmniboxPin(id: "mail", title: "Mail", kind: .link(url: "https://www.icloud.com/mail")),
        OmniboxPin(id: "calendar", title: "Calendar", kind: .link(url: "https://www.icloud.com/calendar")),
        OmniboxPin(id: "social", title: "Social", kind: .folder(links: [
          OmniboxRemoteSite(url: "https://mastodon.social/", title: "Mastodon"),
          OmniboxRemoteSite(url: "https://bsky.app/", title: "Bluesky"),
        ])),
        OmniboxPin(id: "music", title: "Music", kind: .link(url: "https://music.apple.com/")),
      ]
    )
  }

  public func forgetSearch(_ query: String) async throws(CoreError) {
    recent.withLock { $0.removeAll { $0 == query } }
  }

  private func searchUrl(_ query: String) -> String {
    var components = URLComponents(string: "https://www.google.com/search")
    components?.queryItems = [URLQueryItem(name: "q", value: query)]
    return components?.string ?? "https://www.google.com/"
  }

  static func calculate(_ text: String) -> String? {
    let operators: [Character: (Double, Double) -> Double] = ["+": (+), "-": (-), "*": (*), "/": (/), "×": (*), "÷": (/)]
    for (symbol, operation) in operators {
      let parts = text.split(separator: symbol, maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
      guard parts.count == 2, let lhs = Double(parts[0]), let rhs = Double(parts[1]) else { continue }
      let value = operation(lhs, rhs)
      guard value.isFinite else { return nil }
      return value.rounded() == value && abs(value) < 1e15 ? String(Int64(value)) : String(value)
    }
    return nil
  }
}

extension PreviewCoreServices {
  public var omnibox: (any OmniboxServices)? { PreviewOmnibox.shared }
}
