import SwiftUI

nonisolated public enum HapticEvent: String, CaseIterable, Sendable {
  case selection
  case thresholdArm
  case thresholdDisarm
  case snap
  case commit
  case impact
  case success
  case warning
  case error

  public var minimumInterval: Duration {
    self == .selection ? .milliseconds(35) : .milliseconds(80)
  }

  public var pattern: HapticPattern {
    switch self {
    case .selection: .selection
    case .thresholdArm: .impact(.rigid, intensity: 0.7)
    case .thresholdDisarm: .impact(.soft, intensity: 0.4)
    case .snap: .impact(.light, intensity: 0.6)
    case .commit: .impact(.light, intensity: 1)
    case .impact: .impact(.medium, intensity: 0.8)
    case .success: .notification(.success)
    case .warning: .notification(.warning)
    case .error: .notification(.error)
    }
  }

  public var sensoryFeedback: SensoryFeedback { pattern.sensoryFeedback }
}

nonisolated public enum HapticPattern: Hashable, Sendable {
  public enum Body: Hashable, Sendable {
    case light
    case medium
    case rigid
    case soft
  }

  public enum Outcome: Hashable, Sendable {
    case success
    case warning
    case error
  }

  case selection
  case impact(Body, intensity: Double)
  case notification(Outcome)

  public var sensoryFeedback: SensoryFeedback {
    switch self {
    case .selection: .selection
    case .impact(.light, let intensity): .impact(weight: .light, intensity: intensity)
    case .impact(.medium, let intensity): .impact(weight: .medium, intensity: intensity)
    case .impact(.rigid, let intensity): .impact(flexibility: .rigid, intensity: intensity)
    case .impact(.soft, let intensity): .impact(flexibility: .soft, intensity: intensity)
    case .notification(.success): .success
    case .notification(.warning): .warning
    case .notification(.error): .error
    }
  }
}

nonisolated public struct HapticRateLimiter: Sendable {
  private var lastFired: [HapticEvent: ContinuousClock.Instant] = [:]

  public init() {}

  public mutating func admit(_ event: HapticEvent, at now: ContinuousClock.Instant) -> Bool {
    if let last = lastFired[event], now - last < event.minimumInterval { return false }
    lastFired[event] = now
    return true
  }
}

nonisolated public struct HapticThreshold: Hashable, Sendable {
  public static let prepared: [HapticEvent] = [.thresholdArm, .thresholdDisarm, .commit]

  public private(set) var isArmed = false

  public init() {}

  public mutating func update(armed: Bool) -> HapticEvent? {
    guard armed != isArmed else { return nil }
    isArmed = armed
    return armed ? .thresholdArm : .thresholdDisarm
  }

  public mutating func end(committed: Bool) -> HapticEvent? {
    defer { isArmed = false }
    return committed && !isArmed ? .commit : nil
  }
}
