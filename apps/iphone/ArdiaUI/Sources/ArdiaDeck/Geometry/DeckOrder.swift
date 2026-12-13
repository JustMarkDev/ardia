nonisolated public struct DeckMove: Hashable, Sendable {
  public let id: String
  public let before: String?
}

nonisolated public enum DeckOrder {
  public static func move(_ id: String, over target: String, in order: [String]) -> DeckMove? {
    guard id != target, let from = order.firstIndex(of: id), let to = order.firstIndex(of: target) else { return nil }
    guard to > from else { return DeckMove(id: id, before: target) }
    return DeckMove(id: id, before: order.indices.contains(to + 1) ? order[to + 1] : nil)
  }

  public static func restore(_ id: String, in order: [String], original: [String]) -> DeckMove? {
    guard let at = original.firstIndex(of: id), order.contains(id) else { return nil }
    let later = original[(at + 1)...].first { $0 != id && order.contains($0) }
    let currentNext = order.firstIndex(of: id).flatMap { order.indices.contains($0 + 1) ? order[$0 + 1] : nil }
    guard later != currentNext else { return nil }
    return DeckMove(id: id, before: later)
  }

  public static func merge(shown: [String], live: [String]) -> [String] {
    let alive = Set(live)
    var next = shown.filter { alive.contains($0) }
    var known = Set(next)
    for (offset, id) in live.enumerated() where !known.contains(id) {
      var at = next.endIndex
      for later in live[(offset + 1)...] {
        if let found = next.firstIndex(of: later) {
          at = found
          break
        }
      }
      next.insert(id, at: at)
      known.insert(id)
    }
    return next
  }

  public static func moving(_ id: String, before: String?, in order: [String]) -> [String] {
    guard order.contains(id), before != id else { return order }
    var next = order.filter { $0 != id }
    let at = before.flatMap { next.firstIndex(of: $0) } ?? next.endIndex
    next.insert(id, at: at)
    return next
  }
}
