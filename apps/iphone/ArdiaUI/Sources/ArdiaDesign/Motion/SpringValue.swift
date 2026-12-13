import Foundation

nonisolated public struct SpringValue: Hashable, Sendable {
  public static let restDistance: Double = 0.0005
  public static let restSpeed: Double = 0.01

  public let from: Double
  public let target: Double
  public let velocity: Double
  public let response: Double
  public let damping: Double

  public init(from: Double, target: Double, velocity: Double, token: SpringToken) {
    self.from = from
    self.target = target
    self.velocity = velocity.isFinite ? velocity : 0
    response = max(token.response, 0.001)
    damping = token.damping
  }

  public func value(at t: Double) -> Double {
    state(at: t).value
  }

  public func velocity(at t: Double) -> Double {
    state(at: t).velocity
  }

  public func isSettled(at t: Double, scale: Double = 1) -> Bool {
    let now = state(at: t)
    return abs(now.value - target) < Self.restDistance * scale && abs(now.velocity) < Self.restSpeed * scale
  }

  private func state(at time: Double) -> (value: Double, velocity: Double) {
    let t = max(time, 0)
    let omega = 2 * Double.pi / response
    let x0 = from - target
    let v0 = velocity
    if damping >= 1 {
      let decay = exp(-omega * t)
      let b = v0 + omega * x0
      let x = (x0 + b * t) * decay
      let v = (b - omega * (x0 + b * t)) * decay
      return (target + x, v)
    }
    let zeta = max(damping, 0.0001)
    let omegaD = omega * (1 - zeta * zeta).squareRoot()
    let decay = exp(-zeta * omega * t)
    let a = x0
    let b = (v0 + zeta * omega * x0) / omegaD
    let cosine = cos(omegaD * t)
    let sine = sin(omegaD * t)
    let x = decay * (a * cosine + b * sine)
    let v = decay * ((-zeta * omega) * (a * cosine + b * sine) + (-a * omegaD * sine + b * omegaD * cosine))
    return (target + x, v)
  }
}
