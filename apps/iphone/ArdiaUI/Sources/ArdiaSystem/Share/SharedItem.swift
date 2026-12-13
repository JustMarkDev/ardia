import Foundation

public nonisolated struct SharedItem: Hashable, Sendable {
  public enum Content: Hashable, Sendable {
    case page(CheckedLink)
    case links([CheckedLink])
    case refused(scheme: String)
    case nothing
  }

  public var content: Content
  public var title: String

  public init(content: Content, title: String = "") {
    self.content = content
    self.title = title
  }

  public static let loading = SharedItem(content: .nothing)

  public var link: CheckedLink? {
    if case .page(let link) = content { return link }
    return nil
  }

  public var displayTitle: String {
    title.isEmpty ? (link?.host ?? "") : title
  }

  public func choosing(_ link: CheckedLink) -> SharedItem {
    SharedItem(content: .page(link))
  }
}
