import Foundation

public nonisolated struct SearchHistoryVisit: Hashable, Sendable {
  public var url: String
  public var lastVisitMs: Int64

  public init(url: String, lastVisitMs: Int64) {
    self.url = url
    self.lastVisitMs = lastVisitMs
  }
}

public nonisolated enum SearchHistoryQuery {
  public static let recentLimit = 3
  public static let longestQuery = 500

  static let searchHosts = [
    "google.com", "bing.com", "duckduckgo.com", "ecosia.org", "brave.com", "kagi.com", "startpage.com", "yahoo.com",
    "perplexity.ai", "baidu.com", "yandex.com", "chatgpt.com",
  ]
  static let queryKeys = ["q", "query", "p", "text", "wd", "search_query"]

  public static func query(in url: String) -> String? {
    guard url.utf8.count <= 8192, let components = URLComponents(string: url),
      let scheme = components.scheme?.lowercased(), scheme == "https" || scheme == "http",
      let host = components.host?.lowercased(), isSearchHost(host),
      let encoded = components.percentEncodedQuery, !encoded.isEmpty
    else { return nil }
    let items = encoded.split(separator: "&", omittingEmptySubsequences: false).map { part -> (String, String?) in
      guard let equals = part.firstIndex(of: "=") else { return (decode(part), nil) }
      return (decode(part[..<equals]), decode(part[part.index(after: equals)...]))
    }
    for key in queryKeys {
      guard let value = items.first(where: { $0.0 == key })?.1 else { continue }
      let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
      if !trimmed.isEmpty { return String(trimmed.prefix(longestQuery)) }
    }
    return nil
  }

  public static func recent(_ visits: [SearchHistoryVisit], limit: Int = recentLimit) -> [String] {
    var seen: Set<String> = []
    var queries: [String] = []
    for visit in visits.sorted(by: { $0.lastVisitMs > $1.lastVisitMs }) {
      guard queries.count < limit else { break }
      guard let query = query(in: visit.url), seen.insert(query.lowercased()).inserted else { continue }
      queries.append(query)
    }
    return queries
  }

  public static func urls(matching query: String, in visits: [SearchHistoryVisit]) -> [String] {
    let key = query.lowercased()
    return visits.filter { self.query(in: $0.url)?.lowercased() == key }.map(\.url)
  }

  static func isSearchHost(_ host: String) -> Bool {
    searchHosts.contains { host == $0 || host.hasSuffix("." + $0) }
  }

  static func decode(_ text: Substring) -> String {
    let spaced = text.replacingOccurrences(of: "+", with: " ")
    return spaced.removingPercentEncoding ?? spaced
  }
}
