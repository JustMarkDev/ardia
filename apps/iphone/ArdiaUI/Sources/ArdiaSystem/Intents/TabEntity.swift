import AppIntents
import CoreSpotlight
import Foundation

@AppEntity(schema: .browser.tab)
public struct TabEntity: IndexedEntity {
  public static let defaultQuery = TabEntityQuery()

  public let id: String

  @Property(title: "Title")
  public var name: String

  @Property(title: "URL")
  public var url: URL?

  @Property(title: "Private")
  public var isPrivate: Bool

  public var lastActiveMs: Int64
  public var icon: Data?

  public init(id: String, title: String, url: URL?, lastActiveMs: Int64, icon: Data? = nil) {
    self.id = id
    self.lastActiveMs = lastActiveMs
    self.icon = icon
    name = title
    self.url = url
    isPrivate = false
  }

  public init(_ tab: IntentTab, icon: Data? = nil) {
    self.init(id: tab.id, title: tab.displayTitle, url: URL(string: tab.url), lastActiveMs: tab.lastActiveMs, icon: icon)
  }

  public var host: String? { url.flatMap { WebLink.host(of: $0.absoluteString) } }

  public var displayRepresentation: DisplayRepresentation {
    DisplayRepresentation(
      title: "\(name)",
      subtitle: host.map { "\($0)" },
      image: icon.map { DisplayRepresentation.Image(data: $0) } ?? DisplayRepresentation.Image(systemName: "globe")
    )
  }

  public var attributeSet: CSSearchableItemAttributeSet {
    let attributes = defaultAttributeSet
    attributes.title = name
    attributes.displayName = name
    attributes.contentDescription = host
    attributes.thumbnailData = icon
    if let url {
      attributes.url = url
      attributes.contentURL = url
    }
    if let host { attributes.keywords = [host] }
    attributes.lastUsedDate = Date(timeIntervalSince1970: TimeInterval(lastActiveMs) / 1000)
    return attributes
  }
}
