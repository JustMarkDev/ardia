import ArdiaDesign
import Foundation
import Testing
@testable import ArdiaSearch

struct SearchBackdropTests {
  @Test func blurRampLastsAsLongAsTheStageSpringTakesToReachNinetyFivePercent() {
    let duration = BackdropTiming.ramp.duration
    #expect(duration > 0.148 && duration < 0.156)
    #expect(BackdropTiming.criticalProgress(response: 0.2, at: duration) >= 0.95)
    #expect(BackdropTiming.criticalProgress(response: 0.2, at: duration - 0.004) < 0.95)
  }

  @Test func blurRampUsesTheExpoStageCurve() {
    let ramp = BackdropTiming.curve(reduceMotion: false)
    #expect([ramp.x1, ramp.y1, ramp.x2, ramp.y2] == [0.35, 0, 0.25, 1])
  }

  @Test func reduceMotionEasesOutOverTwoHundredMilliseconds() {
    let reduced = BackdropTiming.curve(reduceMotion: true)
    #expect([reduced.x1, reduced.y1, reduced.x2, reduced.y2] == [0, 0, 0.58, 1])
    #expect(reduced.duration == 0.2)
  }

  @Test func criticalTimeIsZeroForNoProgressAndCapsNearTheEnd() {
    #expect(BackdropTiming.criticalTime(response: 0.2, toReach: 0) == 0)
    #expect(BackdropTiming.criticalTime(response: 0.2, toReach: 2) == BackdropTiming.criticalTime(response: 0.2, toReach: 0.98))
  }

  @Test func clarityPicksTheBlurMaterial() {
    #expect(BackdropMaterial.forClarity(0) == .frosted)
    #expect(BackdropMaterial.forClarity(0.24) == .frosted)
    #expect(BackdropMaterial.forClarity(0.25) == .standard)
    #expect(BackdropMaterial.forClarity(0.5) == .standard)
    #expect(BackdropMaterial.forClarity(0.75) == .standard)
    #expect(BackdropMaterial.forClarity(0.76) == .clear)
    #expect(BackdropMaterial.forClarity(1) == .clear)
  }
}
