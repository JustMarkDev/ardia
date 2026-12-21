import ArdiaShell

nonisolated enum SwipeOrder {
  static func scoped(_ tabs: [CoreTab], to scope: SpaceScope, keeping selectedId: String?) -> [CoreTab] {
    guard scope.isSplit else { return tabs }
    return tabs.filter { $0.id == selectedId || scope.contains($0) }
  }

  static let recentLimit = 8

  static func recent(_ byRecency: [CoreTab], excluding id: String, scope: SpaceScope) -> [CoreTab] {
    Array(byRecency.filter { $0.id != id && scope.contains($0) }.prefix(recentLimit))
  }

  static func line(_ live: [CoreTab], frozen: [String]?) -> [CoreTab] {
    guard let frozen else { return live }
    let byID = Dictionary(live.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let kept = frozen.compactMap { byID[$0] }
    let known = Set(kept.map(\.id))
    return kept + live.filter { !known.contains($0.id) }
  }
}
