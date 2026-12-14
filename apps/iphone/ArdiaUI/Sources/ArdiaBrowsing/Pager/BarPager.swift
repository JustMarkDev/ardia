import ArdiaDesign
import CoreGraphics
import Foundation
import Observation

@Observable
public final class BarPager {
  public let offset: SpringAnimator
  public private(set) var nearest = 0
  public private(set) var visible: ClosedRange<Int> = 0...0
  public private(set) var isMoving = false
  public private(set) var isHeld = false
  public private(set) var origin = 0
  @ObservationIgnored public private(set) var stride: CGFloat = 0
  @ObservationIgnored public private(set) var before = 0
  @ObservationIgnored public private(set) var after = 0
  @ObservationIgnored public var reduceMotion = false
  @ObservationIgnored private var base: CGFloat = 0

  public init(now: @escaping () -> Double = { MediaClock.now() }) {
    offset = SpringAnimator(0, scale: 100, now: now)
    offset.onValue = { [weak self] _ in self?.refresh() }
  }

  public var value: CGFloat { CGFloat(offset.value) }

  public var isArmed: Bool { nearest != 0 }

  public func configure(stride: CGFloat, before: Int, after: Int) {
    guard stride != self.stride || before != self.before || after != self.after else { return }
    self.stride = stride
    self.before = before
    self.after = after
    refresh()
  }

  public func hold() {
    guard isMoving else { return }
    offset.stop()
    isHeld = true
    refresh()
  }

  public func begin() {
    base = CGFloat(offset.stop())
    isHeld = true
    isMoving = true
    refresh()
  }

  public func drag(_ translation: CGFloat) {
    offset.set(Double(PagerPhysics.constrain(base + translation, stride: stride, before: before, after: after)))
  }

  @discardableResult
  public func end(velocity: CGFloat) -> Int {
    isHeld = false
    let current = CGFloat(offset.stop())
    let steps = PagerPhysics.landing(offset: current, velocity: velocity, stride: stride, before: before, after: after)
    let rebased = current + CGFloat(steps) * stride
    if steps != 0 {
      before += steps
      after -= steps
      origin -= steps
      offset.set(Double(rebased))
    }
    guard rebased != 0 else {
      isMoving = false
      origin = 0
      refresh()
      return steps
    }
    isMoving = true
    if reduceMotion {
      offset.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.settled() }
    } else {
      let carried = Motion.handoff.landingVelocity(Double(velocity), from: Double(rebased), to: 0)
      offset.animate(to: 0, velocity: carried, token: Motion.handoff) { [weak self] in self?.settled() }
    }
    return steps
  }

  public func reset() {
    offset.set(0)
    isHeld = false
    isMoving = false
    origin = 0
    refresh()
  }

  private func settled() {
    isMoving = false
    origin = 0
    refresh()
  }

  private func refresh() {
    let value = CGFloat(offset.value)
    if origin != 0, value * CGFloat(origin) >= 0 { origin = 0 }
    let nearest = PagerPhysics.nearest(offset: value, stride: stride, before: before, after: after)
    if nearest != self.nearest { self.nearest = nearest }
    let visible = isMoving || isHeld ? PagerPhysics.visible(offset: value, stride: stride, before: before, after: after) : 0...0
    if visible != self.visible { self.visible = visible }
  }
}
