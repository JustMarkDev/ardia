final class Ticker {
  private var instant = ContinuousClock.now

  func tick() -> ContinuousClock.Instant {
    instant = instant.advanced(by: .seconds(1))
    return instant
  }
}
