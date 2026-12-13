import Foundation

public nonisolated struct IntentTab: Hashable, Sendable, Identifiable {
  public let id: String
  public let title: String
  public let url: String
  public let lastActiveMs: Int64

  public init(id: String, title: String, url: String, lastActiveMs: Int64) {
    self.id = id
    self.title = title
    self.url = url
    self.lastActiveMs = lastActiveMs
  }

  public var host: String? { WebLink.host(of: url) }

  public var displayTitle: String {
    let trimmed = LinkRules.title(title)
    return trimmed.isEmpty ? (host ?? String(localized: "Untitled")) : trimmed
  }
}
