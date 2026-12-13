import Foundation

nonisolated public struct ProgressGate: Hashable, Sendable {
  public enum Step: Hashable, Sendable {
    case show(Double)
    case hold(after: Double)
    case skip
  }

  public static let interval = 1.0 / 30

  public private(set) var shown = 0.0
  public private(set) var pending: Double?
  private var shownAt = -Double.infinity

  public init() {}

  public static func rounded(_ value: Double) -> Double {
    (PageLoadingMotion.unit(value) * 100).rounded() / 100
  }

  public mutating func offer(_ value: Double, at now: Double) -> Step {
    let next = Self.rounded(value)
    guard next != shown else {
      pending = nil
      return .skip
    }
    let waited = now - shownAt
    guard next >= 1 || next < shown || waited >= Self.interval else {
      let wasPending = pending != nil
      pending = next
      return wasPending ? .skip : .hold(after: Self.interval - waited)
    }
    show(next, at: now)
    return .show(next)
  }

  public mutating func flush(at now: Double) -> Double? {
    guard let pending else { return nil }
    show(pending, at: now)
    return pending
  }

  private mutating func show(_ value: Double, at now: Double) {
    shown = value
    shownAt = now
    pending = nil
  }
}
