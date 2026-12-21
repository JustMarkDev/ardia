import Foundation
import Observation

@Observable
public final class SpringAnimator {
  public static let pointScale = 0.25 / SpringValue.restDistance
  public static let firstFrameLead = 1.0 / 60
  public static let longestFrame = 1.0 / 30
  public static let releasedNow = -Double.infinity

  public private(set) var value: Double
  @ObservationIgnored private var spring: SpringValue?
  @ObservationIgnored private var started: Double = 0
  @ObservationIgnored private var lastFrame: Double?
  @ObservationIgnored private var fade: (from: Double, to: Double, duration: Double)?
  @ObservationIgnored private var completion: (() -> Void)?
  @ObservationIgnored private let now: () -> Double
  @ObservationIgnored private let scale: Double
  @ObservationIgnored private var driver: FrameDriver?
  @ObservationIgnored public var onValue: ((Double) -> Void)?

  public init(_ value: Double = 0, scale: Double = 1, now: @escaping () -> Double = { MediaClock.now() }) {
    self.value = value
    self.scale = scale
    self.now = now
  }

  public var isAnimating: Bool { spring != nil || fade != nil }

  public var target: Double { spring?.target ?? fade?.to ?? value }

  public var velocity: Double {
    guard let spring else { return 0 }
    return spring.velocity(at: elapsed)
  }

  public var presented: Double {
    if let spring { return spring.value(at: elapsed) }
    if let fade {
      let t = min(max(elapsed / fade.duration, 0), 1)
      let eased = 1 - pow(1 - t, 3)
      return fade.from + (fade.to - fade.from) * eased
    }
    return value
  }

  public func set(_ value: Double) {
    stop()
    self.value = value
    onValue?(value)
  }

  @discardableResult
  public func stop() -> Double {
    if isAnimating {
      value = presented
      onValue?(value)
    }
    spring = nil
    fade = nil
    completion = nil
    driver?.stop()
    return value
  }

  public func animate(to target: Double, velocity: Double? = nil, token: SpringToken, since began: Double? = nil, completion: (() -> Void)? = nil) {
    let current = presented
    let carried = velocity ?? self.velocity
    spring = SpringValue(from: current, target: target, velocity: carried, token: token)
    fade = nil
    let time = now()
    started = began.map { min(max($0, time - Self.firstFrameLead), time) } ?? time
    lastFrame = nil
    self.completion = completion
    run()
    if began != nil { advanceReleaseFrame(at: time) }
  }

  private func advanceReleaseFrame(at time: Double) {
    guard let spring else { return }
    let elapsed = time - started
    guard elapsed > 0, !spring.isSettled(at: elapsed, scale: scale) else { return }
    lastFrame = time
    value = spring.value(at: elapsed)
    onValue?(value)
  }

  public func land(to target: Double, velocity: Double, token: SpringToken, reduceMotion: Bool, since began: Double? = nil, completion: (() -> Void)? = nil) {
    if reduceMotion {
      ease(to: target, duration: Motion.fadeDuration, completion: completion)
    } else {
      let carried = token.landingVelocity(velocity, from: presented, to: target)
      animate(to: target, velocity: carried, token: token, since: began, completion: completion)
    }
  }

  public func ease(to target: Double, duration: Double, completion: (() -> Void)? = nil) {
    let current = presented
    spring = nil
    fade = (current, target, max(duration, 0.001))
    started = now()
    lastFrame = nil
    self.completion = completion
    run()
  }

  public func tick(at frame: Double? = nil) {
    let time = frame ?? now()
    if let lastFrame {
      started += max(time - lastFrame - Self.longestFrame, 0)
    } else {
      started = max(started, time - Self.firstFrameLead)
    }
    lastFrame = time
    let elapsed = time - started
    if let spring {
      if spring.isSettled(at: elapsed, scale: scale) {
        finish(at: spring.target)
      } else {
        value = spring.value(at: elapsed)
        onValue?(value)
      }
    } else if let fade {
      if elapsed >= fade.duration {
        finish(at: fade.to)
      } else {
        value = presented
        onValue?(value)
      }
    }
  }

  private func finish(at target: Double) {
    value = target
    onValue?(value)
    spring = nil
    fade = nil
    driver?.stop()
    let done = completion
    completion = nil
    done?()
  }

  private var elapsed: Double {
    let time = now()
    let shown = lastFrame.map { min(max(time, $0), $0 + Self.longestFrame) } ?? min(time, started + Self.firstFrameLead)
    return shown - started
  }

  private func run() {
    if driver == nil { driver = FrameDriver { [weak self] in self?.tick(at: $0) } }
    driver?.start()
  }
}
