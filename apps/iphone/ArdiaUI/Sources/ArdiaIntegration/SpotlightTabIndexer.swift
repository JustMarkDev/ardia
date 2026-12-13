import AppIntents
import ArdiaSystem
import CoreSpotlight
import Foundation

public final class SpotlightTabIndexer {
  public static let debounce: Duration = .seconds(1.5)

  private let defaults: UserDefaults
  private let tabs: () -> [IntentTab]
  private let didIndex: () -> Void
  private var pending: Task<Void, Never>?

  public init(defaults: UserDefaults = .standard, tabs: @escaping () -> [IntentTab], indexed: @escaping () -> Void) {
    self.defaults = defaults
    self.tabs = tabs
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
    let current = SpotlightFingerprints.indexable(tabs())
    let fingerprints = SpotlightFingerprints.of(current)
    let change = SpotlightFingerprints.change(from: SpotlightFingerprints.load(from: defaults), to: fingerprints)
    guard !change.isEmpty else { return }
    let index = CSSearchableIndex.default()
    let indexed = Set(change.indexed)
    do {
      if change.resetsIndex {
        try await index.deleteAppEntities(ofType: TabEntity.self)
      } else if !change.removed.isEmpty {
        try await index.deleteAppEntities(identifiedBy: change.removed, ofType: TabEntity.self)
      }
      var entities: [TabEntity] = []
      for tab in current where indexed.contains(tab.id) {
        entities.append(SystemLinkCenter.shared.entity(tab))
        if entities.count.isMultiple(of: 24) { await Task.yield() }
      }
      if !entities.isEmpty { try await index.indexAppEntities(entities) }
    } catch {
      return
    }
    fingerprints.save(to: defaults)
    didIndex()
  }
}
