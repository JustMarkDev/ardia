import SwiftUI
import Testing
@testable import ArdiaDesign

struct MotionTests {
  nonisolated static let springs: [SpringToken] = [Motion.handoff, Motion.layout, Motion.snap, Motion.press, Motion.pressRelease]

  @Test func `a quick tap registers fully and releases before the next tap`() {
    let hold = Motion.pressMinimumHold / .seconds(1)
    let pressing = SpringValue(from: 0, target: 1, velocity: 0, token: Motion.press)
    let depth = pressing.value(at: hold)
    #expect(depth > 0.9)
    let releasing = SpringValue(from: depth, target: 0, velocity: pressing.velocity(at: hold), token: Motion.pressRelease)
    #expect(releasing.value(at: 0.22 - hold) < 0.05)
  }

  @Test(arguments: springs, [-4.0, 0, 6])
  func `the frame driven spring moves exactly like the SwiftUI spring it hands off to`(token: SpringToken, velocity: Double) {
    let ours = SpringValue(from: 0, target: 1, velocity: velocity, token: token)
    for time in stride(from: 0.0, through: 0.6, by: 0.05) {
      #expect(abs(ours.value(at: time) - token.spring.value(target: 1.0, initialVelocity: velocity, time: time)) < 1e-6)
      #expect(abs(ours.velocity(at: time) - token.spring.velocity(target: 1.0, initialVelocity: velocity, time: time)) < 1e-5)
    }
  }

  @Test(arguments: springs)
  func `motion springs settle without passing their target when released from rest`(token: SpringToken) {
    let spring = SpringValue(from: 0, target: 1, velocity: 0, token: token)
    let path = stride(from: 0.0, through: 2.0, by: 0.002).map(spring.value(at:))
    #expect(path.allSatisfy { $0 <= 1 })
    #expect(zip(path, path.dropFirst()).allSatisfy { $0 <= $1 })
    #expect(spring.isSettled(at: 2))
  }

  @Test func `a landing keeps a slow flick and trims a fast one so it never overshoots`() {
    let token = Motion.handoff
    let fast = 40.0
    let raw = SpringValue(from: 0.6, target: 1, velocity: fast, token: token)
    #expect(stride(from: 0.0, through: 1.0, by: 0.002).map(raw.value(at:)).max() ?? 0 > 1)

    let landing = token.landingVelocity(fast, from: 0.6, to: 1)
    #expect(landing < fast && landing > 0)
    let trimmed = SpringValue(from: 0.6, target: 1, velocity: landing, token: token)
    #expect(stride(from: 0.0, through: 1.0, by: 0.002).map(trimmed.value(at:)).allSatisfy { $0 <= 1 + 1e-9 })

    #expect(token.landingVelocity(2, from: 0.6, to: 1) == 2)
    #expect(token.landingVelocity(-30, from: 0.6, to: 1) == -30)
    #expect(token.landingVelocity(.nan, from: 0.6, to: 1) == 0)
    #expect(token.landingVelocity(40, from: 1, to: 1) == 0)
  }

  @Test func `retargeting a running spring keeps its position and velocity`() {
    var clock = 0.0
    let animator = SpringAnimator(0, now: { clock })
    animator.animate(to: 10, velocity: 0, token: Motion.handoff)
    clock = 0.06
    let position = animator.presented
    let velocity = animator.velocity
    #expect(position > 0 && position < 10 && velocity > 0)

    animator.animate(to: 20, token: Motion.layout)
    #expect(abs(animator.presented - position) < 1e-9)
    #expect(abs(animator.velocity - velocity) < 1e-9)

    animator.animate(to: 0, velocity: -5, token: Motion.layout)
    #expect(abs(animator.velocity + 5) < 1e-9)
  }

  @Test func `stopping catches the spring where it is and a settled spring lands exactly`() {
    var clock = 0.0
    let animator = SpringAnimator(0, now: { clock })
    animator.animate(to: 10, token: Motion.layout)
    clock = 0.1
    let mid = animator.presented
    #expect(animator.stop() == mid)
    #expect(!animator.isAnimating && animator.velocity == 0)

    var finished = false
    animator.animate(to: 0, velocity: -5, token: Motion.layout) { finished = true }
    clock = 5
    animator.tick()
    #expect(animator.value == 0 && !animator.isAnimating && finished)
  }

  @Test func `relative velocity is the share of the remaining distance per second`() {
    #expect(Motion.relativeVelocity(500, over: 100) == 5)
    #expect(Motion.relativeVelocity(300, over: 0) == 0)
    #expect(Motion.relativeVelocity(9000, over: 10) == 30)
    #expect(Motion.relativeVelocity(-9000, over: 10) == -30)
  }
}
