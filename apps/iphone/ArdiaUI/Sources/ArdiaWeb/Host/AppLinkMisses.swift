import Foundation

nonisolated struct AppLinkMisses: Sendable {
  static let lifetime: Duration = .seconds(600)
  static let limit = 256

  private var misses: [String: ContinuousClock.Instant] = [:]

  static func key(for url: URL) -> String? {
    guard var components = URLComponents(url: url, resolvingAgainstBaseURL: true),
      let host = components.host?.lowercased(), !host.isEmpty
    else { return nil }
    components.scheme = components.scheme?.lowercased()
    components.host = host
    components.fragment = nil
    return components.string
  }

  func contains(_ key: String, at now: ContinuousClock.Instant) -> Bool {
    guard let missed = misses[key] else { return false }
    return now - missed < Self.lifetime
  }

  mutating func insert(_ key: String, at now: ContinuousClock.Instant) {
    if misses.count >= Self.limit {
      misses = misses.filter { now - $0.value < Self.lifetime }
      if misses.count >= Self.limit, let oldest = misses.min(by: { $0.value < $1.value })?.key { misses[oldest] = nil }
    }
    misses[key] = now
  }
}
