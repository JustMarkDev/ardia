import Foundation

nonisolated public struct PullRefreshHold: Hashable, Sendable {
  public static let startGrace: Duration = .seconds(2)

  public private(set) var pulledAt: Int?

  public init() {}

  public var isHolding: Bool { pulledAt != nil }

  public mutating func pulled(generation: Int) {
    pulledAt = generation
  }

  public mutating func release() {
    pulledAt = nil
  }

  public mutating func ends(loading: Bool, committed: Bool, generation: Int) -> Bool {
    guard let pulledAt, generation > pulledAt else { return false }
    guard committed || !loading else { return false }
    self.pulledAt = nil
    return true
  }

  public mutating func endsUnstarted(generation: Int) -> Bool {
    guard let pulledAt, generation == pulledAt else { return false }
    self.pulledAt = nil
    return true
  }
}
