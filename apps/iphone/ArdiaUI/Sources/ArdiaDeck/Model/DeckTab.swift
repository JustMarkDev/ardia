import Foundation

nonisolated public struct DeckTab: Identifiable, Hashable, Sendable {
  public var id: String
  public var url: String
  public var title: String
  public var host: String
  public var isPrivate: Bool
  public var spaceId: String?
  public var receivedFrom: String?
  public var isPinned: Bool
  public var groupID: String?
  public var groupName: String?

  public init(
    id: String,
    url: String,
    title: String,
    host: String,
    isPrivate: Bool,
    spaceId: String? = nil,
    receivedFrom: String? = nil,
    isPinned: Bool = false,
    groupID: String? = nil,
    groupName: String? = nil
  ) {
    self.id = id
    self.url = url
    self.title = title
    self.host = host
    self.isPrivate = isPrivate
    self.spaceId = spaceId
    self.receivedFrom = receivedFrom
    self.isPinned = isPinned
    self.groupID = groupID
    self.groupName = groupName
  }

  public static let newTabTitle = "New Tab"

  public var displayTitle: String {
    if !title.isEmpty { return title }
    if !host.isEmpty { return host }
    return Self.newTabTitle
  }

  public var isWeb: Bool {
    let lower = url.lowercased()
    return lower.hasPrefix("https://") || lower.hasPrefix("http://")
  }

  public var webURL: URL? { isWeb ? URL(string: url) : nil }

  public var searchText: String {
    let base = displayTitle + " " + url + (groupName.map { " " + $0 } ?? "")
    return isPrivate ? "Incognito " + base : base
  }

  public func matches(_ query: String) -> Bool {
    let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return true }
    return searchText.localizedStandardContains(trimmed)
  }
}
