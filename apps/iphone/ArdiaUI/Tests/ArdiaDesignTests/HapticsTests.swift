import SwiftUI
import Testing
@testable import ArdiaDesign

struct HapticsTests {
  @Test func `selection ticks may repeat every 35 ms and every other event every 80 ms`() {
    var limiter = HapticRateLimiter()
    let start = ContinuousClock.now
    let results = [
      limiter.admit(.selection, at: start),
      limiter.admit(.selection, at: start + .milliseconds(34)),
      limiter.admit(.selection, at: start + .milliseconds(35)),
      limiter.admit(.commit, at: start),
      limiter.admit(.commit, at: start + .milliseconds(79)),
      limiter.admit(.commit, at: start + .milliseconds(80)),
    ]
    #expect(results == [true, false, true, true, false, true])
  }

  @Test func `the service plays, limits and honors the switch`() {
    var now = ContinuousClock.now
    let haptics = Haptics(now: { now }, recordsPlayed: true)
    #expect(haptics.play(.success))
    #expect(!haptics.play(.success))
    #expect(!haptics.play(nil))
    now += .milliseconds(100)
    haptics.isEnabled = false
    #expect(!haptics.play(.success))
    haptics.isEnabled = true
    #expect(haptics.play(.success))
    #expect(haptics.played == [.success, .success])
  }

  @Test(arguments: [
    ([false, true, true, true, false, true], true, [HapticEvent.thresholdArm, .thresholdDisarm, .thresholdArm]),
    ([false, false, false], true, [.commit]),
    ([true, false], false, [.thresholdArm, .thresholdDisarm]),
    ([false, false], false, []),
  ])
  func `a gesture feels its threshold once per crossing and a flick still feels its commit`(armed: [Bool], committed: Bool, expected: [HapticEvent]) {
    var now = ContinuousClock.now
    let haptics = Haptics(now: { now }, recordsPlayed: true)
    var threshold = HapticThreshold()
    haptics.begin(&threshold)
    for state in armed {
      haptics.track(&threshold, armed: state)
      now += .milliseconds(100)
    }
    haptics.end(&threshold, committed: committed)
    #expect(haptics.played == expected)
    #expect(!threshold.isArmed)
  }

  @Test func `arming is firmer than disarming and a commit is firmer than a snap`() throws {
    guard case .impact(let armBody, let arm) = HapticEvent.thresholdArm.pattern,
      case .impact(let disarmBody, let disarm) = HapticEvent.thresholdDisarm.pattern,
      case .impact(_, let commit) = HapticEvent.commit.pattern,
      case .impact(_, let snap) = HapticEvent.snap.pattern
    else {
      Issue.record("threshold, commit and snap are impacts")
      return
    }
    #expect(armBody == .rigid && disarmBody == .soft)
    #expect(arm > disarm && commit > snap)
    #expect(HapticEvent.success.sensoryFeedback == .success)
    #expect(HapticEvent.warning.sensoryFeedback == .warning)
    #expect(HapticEvent.error.sensoryFeedback == .error)
    #expect(HapticEvent.selection.sensoryFeedback == .selection)
  }
}
