import Foundation

public nonisolated struct SystemTabCandidate: Hashable, Sendable {
  public var id: String
  public var title: String
  public var url: String
  public var isPrivate: Bool
  public var lastActiveMs: Int64

  public init(id: String, title: String, url: String, isPrivate: Bool, lastActiveMs: Int64) {
    self.id = id
    self.title = title
    self.url = url
    self.isPrivate = isPrivate
    self.lastActiveMs = lastActiveMs
  }

  public static func recentTabs(_ candidates: [SystemTabCandidate]) -> [SystemTab] {
    let shown = candidates
      .filter { !$0.isPrivate }
      .sorted { $0.lastActiveMs > $1.lastActiveMs }
      .compactMap { SystemTab(title: $0.title, url: $0.url, tabID: $0.id).sanitized() }
      .filter { $0.tabID != nil }
    return Array(shown.prefix(SystemSnapshot.recentTabLimit))
  }
}
