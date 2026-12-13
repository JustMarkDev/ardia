import ArdiaSystem
import Foundation

public nonisolated struct IntentBookmark: Hashable, Sendable, Identifiable {
  public let id: String
  public let title: String
  public let url: String

  public init?(id: String, title: String, url: String) {
    guard let cleanID = IntentInput.bookmarkID(id), let cleanURL = WebLink.clean(url) else { return nil }
    self.id = cleanID
    self.url = cleanURL
    let trimmed = LinkRules.title(title)
    self.title = trimmed.isEmpty ? (WebLink.host(of: cleanURL) ?? cleanURL) : trimmed
  }

  public var host: String? { WebLink.host(of: url) }
}

public nonisolated struct BookmarkWalkNode: Hashable, Sendable {
  public let id: String
  public let title: String
  public let url: String?

  public init(id: String, title: String, url: String?) {
    self.id = id
    self.title = title
    self.url = url
  }
}
