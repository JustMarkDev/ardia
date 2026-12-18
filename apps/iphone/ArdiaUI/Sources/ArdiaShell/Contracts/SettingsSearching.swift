nonisolated public struct SettingsSearchResult: Hashable, Sendable {
  public let page: String?
  public let title: String
  public let path: String?
  public let systemImage: String

  public init(page: String?, title: String, path: String?, systemImage: String) {
    self.page = page
    self.title = title
    self.path = path
    self.systemImage = systemImage
  }
}

public protocol SettingsSearching {
  func suggestions(for query: String) -> [SettingsSearchResult]
}
