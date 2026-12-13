import Foundation

nonisolated public struct PageProcessRecovery: Hashable, Sendable {
  public enum Step: Hashable, Sendable {
    case wait
    case reload
    case showFailure
  }

  public static let retryWindow: TimeInterval = 60

  public private(set) var awaitsReload = false
  public private(set) var isReloading = false
  public private(set) var showsFailure = false
  private var recoveredAt: TimeInterval?
  private var committedHost: String?

  public init() {}

  public mutating func processEnded(shown: Bool, at now: TimeInterval) -> Step {
    let diedRightAfterRecovery = recoveredAt.map { now - $0 < Self.retryWindow } ?? false
    if shown, isReloading || diedRightAfterRecovery {
      isReloading = false
      awaitsReload = false
      recoveredAt = nil
      showsFailure = true
      return .showFailure
    }
    isReloading = false
    awaitsReload = true
    return shown ? .reload : .wait
  }

  public func pageShown() -> Step {
    awaitsReload ? .reload : .wait
  }

  public mutating func reloadStarted() {
    guard awaitsReload else { return }
    awaitsReload = false
    isReloading = true
  }

  public mutating func personReloaded() {
    recoveredAt = nil
    guard showsFailure else { return }
    showsFailure = false
    awaitsReload = true
  }

  public mutating func pageCommitted(host: String?) {
    if host != committedHost { recoveredAt = nil }
    committedHost = host
  }

  @discardableResult
  public mutating func loadFinished(at now: TimeInterval) -> Bool {
    guard isReloading else { return false }
    isReloading = false
    recoveredAt = now
    return true
  }

  public mutating func loadFailed() {
    isReloading = false
  }
}
