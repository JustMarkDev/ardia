import AppIntents
import ArdiaSystem
import CoreSpotlight
import Foundation

public final class SpotlightTabIndexer {
  public static let debounce: Duration = .seconds(1.5)

  private let defaults: UserDefaults
  private let tabs: () -> [IntentTab]
  private let icons: SiteIcons?
  private let emptyIndex: () async throws -> Void
  private let didIndex: () -> Void
  private var pending: Task<Void, Never>?

  public init(
    defaults: UserDefaults = .standard, tabs: @escaping () -> [IntentTab], icons: SiteIcons? = nil,
    emptyIndex: @escaping () async throws -> Void = SpotlightTabIndexer.deleteEveryTab, indexed: @escaping () -> Void
  ) {
    self.defaults = defaults
    self.tabs = tabs
    self.icons = icons
    self.emptyIndex = emptyIndex
    didIndex = indexed
  }

  public static func deleteEveryTab() async throws {
    guard CSSearchableIndex.isIndexingAvailable() else { return }
    try await CSSearchableIndex.default().deleteAppEntities(ofType: TabEntity.self)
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

  public func forgetAll() async -> Bool {
    pending?.cancel()
    await pending?.value
    do { try await emptyIndex() } catch { return false }
    SpotlightFingerprints(values: [:]).save(to: defaults)
    didIndex()
    return true
  }

  func reindex() async {
    let current = SpotlightFingerprints.indexable(tabs())
    let fingerprints = SpotlightFingerprints.of(current)
    let previous = SpotlightFingerprints.load(from: defaults)
    let change = SpotlightFingerprints.change(from: previous, to: fingerprints)
    guard !change.isEmpty else { return }
    let indexed = Set(change.indexed)
    let changed = current.filter { indexed.contains($0.id) }
    let rendered = await icons?.prepare(changed.map(\.url))
    guard !Task.isCancelled else { return }
    let index = CSSearchableIndex.default()
    do {
      if change.resetsIndex {
        try await index.deleteAppEntities(ofType: TabEntity.self)
        SpotlightFingerprints(values: [:]).save(to: defaults)
      } else if !change.removed.isEmpty {
        try await index.deleteAppEntities(identifiedBy: change.removed, ofType: TabEntity.self)
        if var remaining = previous?.values {
          for id in change.removed { remaining.removeValue(forKey: id) }
          SpotlightFingerprints(values: remaining).save(to: defaults)
        }
      }
      let entities = changed.map { TabEntity($0, icon: rendered?.icon(for: $0.url)) }
      guard !Task.isCancelled else { return }
      if !entities.isEmpty { try await index.indexAppEntities(entities) }
    } catch {
      return
    }
    fingerprints.save(to: defaults)
    didIndex()
  }
}
