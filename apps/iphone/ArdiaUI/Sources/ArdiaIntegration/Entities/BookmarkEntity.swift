import AppIntents
import ArdiaSystem
import CoreSpotlight
import Foundation

@AppEntity(schema: .browser.bookmark)
public struct BookmarkEntity: IndexedEntity {
  public static let defaultQuery = BookmarkEntityQuery()

  public let id: String

  @Property(title: "Title")
  public var name: String

  @Property(title: "URL")
  public var url: URL

  public var icon: Data?

  public init?(_ bookmark: IntentBookmark, icon: Data? = nil) {
    guard let url = URL(string: bookmark.url) else { return nil }
    id = bookmark.id
    self.icon = icon
    name = bookmark.title
    self.url = url
  }

  public var host: String? { WebLink.host(of: url.absoluteString) }

  public var displayRepresentation: DisplayRepresentation {
    DisplayRepresentation(
      title: "\(name)",
      subtitle: host.map { "\($0)" },
      image: icon.map { DisplayRepresentation.Image(data: $0) } ?? DisplayRepresentation.Image(systemName: "book")
    )
  }

  public var attributeSet: CSSearchableItemAttributeSet {
    let attributes = defaultAttributeSet
    attributes.title = name
    attributes.displayName = name
    attributes.contentDescription = host
    attributes.thumbnailData = icon
    attributes.url = url
    attributes.contentURL = url
    if let host { attributes.keywords = [host] }
    return attributes
  }
}

public nonisolated struct BookmarkEntityQuery: EntityStringQuery {
  public static let matchLimit = 50
  public static let suggestionLimit = 12

  public init() {}

  @MainActor
  public func entities(for identifiers: [BookmarkEntity.ID]) async throws -> [BookmarkEntity] {
    let wanted = Set(identifiers.compactMap(IntentInput.bookmarkID))
    guard let integration = SystemIntegration.current else { return [] }
    return await integration.entities(integration.bookmarks().filter { wanted.contains($0.id) })
  }

  @MainActor
  public func suggestedEntities() async throws -> [BookmarkEntity] {
    guard let integration = SystemIntegration.current, integration.revealsBrowsingData else { return [] }
    return await integration.entities(Array(integration.bookmarks().prefix(Self.suggestionLimit)))
  }

  @MainActor
  public func entities(matching string: String) async throws -> [BookmarkEntity] {
    guard let integration = SystemIntegration.current, integration.revealsBrowsingData else { return [] }
    return await integration.entities(BookmarkCatalog.matching(string, in: integration.bookmarks(), limit: Self.matchLimit))
  }
}
