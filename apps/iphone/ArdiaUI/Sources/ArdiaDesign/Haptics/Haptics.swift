import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

@Observable
public final class Haptics {
  public var isEnabled = true

  @ObservationIgnored private var limiter = HapticRateLimiter()
  @ObservationIgnored private let now: () -> ContinuousClock.Instant
  @ObservationIgnored public private(set) var played: [HapticEvent] = []
  @ObservationIgnored private let recordsPlayed: Bool

  #if canImport(UIKit)
  @ObservationIgnored private let selection = UISelectionFeedbackGenerator()
  @ObservationIgnored private let notification = UINotificationFeedbackGenerator()
  @ObservationIgnored private let impacts: [HapticPattern.Body: UIImpactFeedbackGenerator] = [
    .light: UIImpactFeedbackGenerator(style: .light),
    .medium: UIImpactFeedbackGenerator(style: .medium),
    .rigid: UIImpactFeedbackGenerator(style: .rigid),
    .soft: UIImpactFeedbackGenerator(style: .soft),
  ]
  #endif

  public init(now: @escaping () -> ContinuousClock.Instant = { .now }, recordsPlayed: Bool = false) {
    self.now = now
    self.recordsPlayed = recordsPlayed
  }

  public func prepare(_ events: HapticEvent...) {
    guard isEnabled else { return }
    #if canImport(UIKit)
    for event in events {
      switch event.pattern {
      case .selection: selection.prepare()
      case .impact(let body, _): impacts[body]?.prepare()
      case .notification: notification.prepare()
      }
    }
    #endif
  }

  @discardableResult
  public func play(_ event: HapticEvent?) -> Bool {
    guard let event, isEnabled, limiter.admit(event, at: now()) else { return false }
    if recordsPlayed { played.append(event) }
    #if canImport(UIKit)
    switch event.pattern {
    case .selection: selection.selectionChanged()
    case .impact(let body, let intensity): impacts[body]?.impactOccurred(intensity: intensity)
    case .notification(.success): notification.notificationOccurred(.success)
    case .notification(.warning): notification.notificationOccurred(.warning)
    case .notification(.error): notification.notificationOccurred(.error)
    }
    #endif
    return true
  }

  public func begin(_ threshold: inout HapticThreshold) {
    threshold = HapticThreshold()
    for event in HapticThreshold.prepared { prepare(event) }
  }

  public func track(_ threshold: inout HapticThreshold, armed: Bool) {
    play(threshold.update(armed: armed))
  }

  public func end(_ threshold: inout HapticThreshold, committed: Bool) {
    play(threshold.end(committed: committed))
  }
}

extension EnvironmentValues {
  @Entry public var haptics: Haptics? = nil
}
