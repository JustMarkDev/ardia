import Synchronization

nonisolated final class LevelMeter: Sendable {
  static let interval: Duration = .milliseconds(33)

  private let last = Mutex<ContinuousClock.Instant?>(nil)

  func admit(at now: ContinuousClock.Instant) -> Bool {
    last.withLock { last in
      if let previous = last, now - previous < Self.interval { return false }
      last = now
      return true
    }
  }
}
