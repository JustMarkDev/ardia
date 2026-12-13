import Foundation

nonisolated public struct RecentOpens: Sendable {
  public static let window: Duration = .seconds(10)
  public static let capacity = 16

  private var entries: [(url: String, at: ContinuousClock.Instant)] = []

  public init() {}

  public mutating func admit(_ url: String, at now: ContinuousClock.Instant) -> Bool {
    entries.removeAll { now - $0.at >= Self.window }
    if entries.contains(where: { $0.url == url }) { return false }
    entries.append((url, now))
    if entries.count > Self.capacity { entries.removeFirst(entries.count - Self.capacity) }
    return true
  }
}
