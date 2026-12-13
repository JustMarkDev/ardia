import ArdiaSystem
import Foundation

public final class BookmarkCatalog {
  public static let bookmarkLimit = 2000
  public static let folderLimit = 400
  public static let freshness: Duration = .seconds(30)

  public typealias Children = (String?) async throws -> [BookmarkWalkNode]

  private let children: Children
  private let now: () -> ContinuousClock.Instant
  private var cached: [IntentBookmark]?
  private var loadedAt: ContinuousClock.Instant?
  private var loading: Task<[IntentBookmark], Never>?

  public init(children: @escaping Children, now: @escaping () -> ContinuousClock.Instant = { .now }) {
    self.children = children
    self.now = now
  }

  public func bookmarks() async -> [IntentBookmark] {
    if let cached, let loadedAt, now() - loadedAt < Self.freshness { return cached }
    if let loading { return await loading.value }
    let children = children
    let task = Task { await Self.walk(children: children) }
    loading = task
    let result = await task.value
    loading = nil
    cached = result
    loadedAt = now()
    return result
  }

  public func invalidate() {
    loadedAt = nil
  }

  public static func walk(
    children: Children, bookmarkLimit: Int = bookmarkLimit, folderLimit: Int = folderLimit
  ) async -> [IntentBookmark] {
    var found: [IntentBookmark] = []
    var seen = Set<String>()
    var visited = Set<String>()
    var folders: [String?] = [nil]
    var opened = 0
    while !folders.isEmpty, opened < folderLimit, found.count < bookmarkLimit {
      let folder = folders.removeFirst()
      opened += 1
      guard let nodes = try? await children(folder) else { continue }
      for node in nodes {
        if let url = node.url {
          guard found.count < bookmarkLimit, let bookmark = IntentBookmark(id: node.id, title: node.title, url: url),
            seen.insert(bookmark.id).inserted
          else { continue }
          found.append(bookmark)
        } else if visited.insert(node.id).inserted {
          folders.append(node.id)
        }
      }
    }
    return found
  }

  public static func matching(_ query: String, in bookmarks: [IntentBookmark], limit: Int) -> [IntentBookmark] {
    let needle = LinkRules.label(query, limit: LinkRules.longestQuery)
    guard !needle.isEmpty else { return Array(bookmarks.prefix(max(0, limit))) }
    let titled = bookmarks.filter { $0.title.localizedStandardContains(needle) }
    let titledIDs = Set(titled.map(\.id))
    let addressed = bookmarks.filter { !titledIDs.contains($0.id) && $0.url.localizedStandardContains(needle) }
    return Array((titled + addressed).prefix(max(0, limit)))
  }
}
