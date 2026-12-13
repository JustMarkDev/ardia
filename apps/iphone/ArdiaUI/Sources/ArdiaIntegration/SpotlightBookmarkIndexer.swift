import AppIntents
import ArdiaSystem
import CoreSpotlight
import Foundation

public final class SpotlightBookmarkIndexer {
  public static let debounce: Duration = .seconds(2)

  private let defaults: UserDefaults
  private let bookmarks: () async -> [IntentBookmark]
  private let entity: (IntentBookmark) -> BookmarkEntity?
  private let didIndex: () -> Void
  private var pending: Task<Void, Never>?

  public init(
    defaults: UserDefaults = .standard,
    bookmarks: @escaping () async -> [IntentBookmark],
    entity: @escaping (IntentBookmark) -> BookmarkEntity?,
    indexed: @escaping () -> Void
  ) {
    self.defaults = defaults
    self.bookmarks = bookmarks
    self.entity = entity
    didIndex = indexed
  }

  public func scheduleUpdate() {
    guard CSSearchableIndex.isIndexingAvailable() else { return }
    pending?.cancel()
    pending = Task { [weak self] in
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
    let index = CSSearchableIndex.default()
    let indexed = Set(change.indexed)
    do {
      if change.resetsIndex {
        try await index.deleteAppEntities(ofType: BookmarkEntity.self)
      } else if !change.removed.isEmpty {
        try await index.deleteAppEntities(identifiedBy: change.removed, ofType: BookmarkEntity.self)
      }
      var entities: [BookmarkEntity] = []
      for bookmark in current where indexed.contains(bookmark.id) {
        if let made = entity(bookmark) { entities.append(made) }
        if entities.count.isMultiple(of: 24) { await Task.yield() }
      }
      if !entities.isEmpty { try await index.indexAppEntities(entities) }
    } catch {
      return
    }
    fingerprints.save(to: defaults, key: key)
    didIndex()
  }
}
