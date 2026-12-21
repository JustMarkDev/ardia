import SwiftUI

nonisolated public struct SpringToken: Hashable, Sendable {
  public let response: Double
  public let damping: Double

  public init(response: Double, damping: Double) {
    self.response = response
    self.damping = damping
  }

  public var spring: Spring { Spring(response: response, dampingRatio: damping) }

  public var animation: Animation { .spring(response: response, dampingFraction: damping) }

  public func animation(reduceMotion: Bool) -> Animation {
    reduceMotion ? Motion.fade : animation
  }

  public func animation(initialVelocity: Double) -> Animation {
    .interpolatingSpring(spring, initialVelocity: initialVelocity)
  }

  public func animation(velocity: Double, over distance: Double) -> Animation {
    animation(initialVelocity: Motion.relativeVelocity(velocity, over: distance))
  }

  public var angularFrequency: Double { 2 * Double.pi / max(response, 0.001) }

  public func momentum(_ velocity: Double, from: Double, to target: Double, restSpeed: Double) -> SpringToken {
    let distance = abs(target - from)
    let speed = velocity * (target - from >= 0 ? 1 : -1)
    guard damping >= 1, velocity.isFinite, distance > 0, speed > 0 else { return self }
    let decay = speed / distance
    let omega = angularFrequency
    let carried = decay >= omega ? decay : min(omega, max(2 * decay, omega / (1 + speed / max(restSpeed, 0.001))))
    return SpringToken(response: 2 * Double.pi / carried, damping: damping)
  }

  public func landingVelocity(_ velocity: Double, from: Double, to target: Double) -> Double {
    guard velocity.isFinite else { return 0 }
    let distance = target - from
    guard damping >= 1 else { return velocity }
    guard distance != 0 else { return 0 }
    guard velocity * distance > 0 else { return velocity }
    let limit = angularFrequency * abs(distance)
    return min(max(velocity, -limit), limit)
  }
}

nonisolated public struct CurveToken: Hashable, Sendable {
  public let x1: Double
  public let y1: Double
  public let x2: Double
  public let y2: Double
  public let duration: Double

  public init(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, duration: Double) {
    self.x1 = x1
    self.y1 = y1
    self.x2 = x2
    self.y2 = y2
    self.duration = duration
  }

  public var animation: Animation { .timingCurve(x1, y1, x2, y2, duration: duration) }
}

nonisolated public enum Motion {
  public static let handoff = SpringToken(response: 0.3, damping: 1)
  public static let layout = SpringToken(response: 0.26, damping: 1)
  public static let snap = SpringToken(response: 0.2, damping: 1)
  public static let press = SpringToken(response: 0.1, damping: 1)
  public static let pressRelease = SpringToken(response: 0.18, damping: 1)
  public static let stage = SpringToken(response: 0.5, damping: 1)
  public static let glide = SpringToken(response: 0.42, damping: 1)

  public static let pressMinimumHold: Duration = .milliseconds(70)
  public static let pressDelayWhileScrolling: Duration = .milliseconds(150)
  public static let pressSlop: CGFloat = 10

  public static let fadeDuration = 0.15
  public static let fade = Animation.easeOut(duration: fadeDuration)
  public static let depart = CurveToken(0.2, 0, 0, 1, duration: 0.2)
  public static let contentHide = CurveToken(0.2, 0.55, 0.25, 1, duration: 0.18)
  public static let contentOut = CurveToken(0.2, 0.65, 0.28, 1, duration: 0.09)
  public static let crossfade = CurveToken(0.42, 0, 0.58, 1, duration: fadeDuration)
  public static let glassMaterialize = Animation.spring(duration: 0.3, bounce: 0)

  public static func relativeVelocity(_ velocity: Double, over distance: Double) -> Double {
    guard distance.isFinite, velocity.isFinite, abs(distance) > 0.001 else { return 0 }
    return min(max(velocity / distance, -30), 30)
  }
}
