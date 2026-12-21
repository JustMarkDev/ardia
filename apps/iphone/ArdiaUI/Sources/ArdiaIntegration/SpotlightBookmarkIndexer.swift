import AppIntents
import ArdiaSystem
import CoreSpotlight
import Foundation

public final class SpotlightBookmarkIndexer {
  public static let debounce: Duration = .seconds(2)

  private let defaults: UserDefaults
  private let bookmarks: () async -> [IntentBookmark]
  private let entity: (IntentBookmark, Data?) -> BookmarkEntity?
  private let icons: SiteIcons?
  private let didIndex: () -> Void
  private var pending: Task<Void, Never>?

  public init(
    defaults: UserDefaults = .standard,
    bookmarks: @escaping () async -> [IntentBookmark],
    entity: @escaping (IntentBookmark, Data?) -> BookmarkEntity?,
    icons: SiteIcons? = nil,
    indexed: @escaping () -> Void
  ) {
    self.icons = icons
    self.defaults = defaults
    self.bookmarks = bookmarks
    self.entity = entity
    didIndex = indexed
  }

  public func scheduleUpdate() {
    guard CSSearchableIndex.isIndexingAvailable() else { return }
    pending?.cancel()
    pending = Task(priority: .utility) { [weak self] in
      try? await Task.sleep(for: Self.debounce)
      guard !Task.isCancelled else { return }
      await self?.reindex()
    }
  }

  func reindex() async {
    let current = Array(await bookmarks().prefix(SpotlightFingerprints.limit))
    guard !Task.isCancelled else { return }
    let key = SpotlightFingerprints.bookmarksKey
    let fingerprints = SpotlightFingerprints.of(entries: current.map { ($0.id, [$0.title, $0.url]) })
    let change = SpotlightFingerprints.change(from: SpotlightFingerprints.load(from: defaults, key: key), to: fingerprints)
    guard !change.isEmpty else { return }
    let indexed = Set(change.indexed)
    let changed = current.filter { indexed.contains($0.id) }
    let rendered = await icons?.prepare(changed.map(\.url))
    guard !Task.isCancelled else { return }
    let index = CSSearchableIndex.default()
    do {
      if change.resetsIndex {
        try await index.deleteAppEntities(ofType: BookmarkEntity.self)
      } else if !change.removed.isEmpty {
        try await index.deleteAppEntities(identifiedBy: change.removed, ofType: BookmarkEntity.self)
      }
      let entities = changed.compactMap { entity($0, rendered?.icon(for: $0.url)) }
      guard !Task.isCancelled else { return }
      if !entities.isEmpty { try await index.indexAppEntities(entities) }
    } catch {
      return
    }
    fingerprints.save(to: defaults, key: key)
    didIndex()
  }
}
