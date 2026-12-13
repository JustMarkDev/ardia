import ArdiaDesign
import SwiftUI

nonisolated enum OnboardingMotion {
  static let stepTravel: CGFloat = 72
  static let step = CurveToken(0.05, 0.7, 0.1, 1, duration: 0.3)
  static let stepReduced = CurveToken(0, 0, 0.58, 1, duration: 0.15)
  static let rise = CurveToken(0.2, 0, 0, 1, duration: 0.36)
  static let riseReduced = CurveToken(0, 0, 0.58, 1, duration: 0.3)
  static let riseDelay = 0.05
  static let tiltFrom = -18.0
  static let tiltTo = -6.0
  static let iconScaleFrom: CGFloat = 0.7
  static let wordsRise: CGFloat = 16
  static let headingFocusDelay = Duration.milliseconds(350)
  static let sketchSwap = SpringToken(response: 0.42, damping: 0.9)
  static let swipeSlop: CGFloat = 16
  static let swipeCommit: CGFloat = 140
  static let swipeFollow: CGFloat = 0.35
  static let swipeResist: CGFloat = 0.08

  static func step(reduceMotion: Bool) -> Animation {
    (reduceMotion ? stepReduced : step).animation
  }

  static func rise(reduceMotion: Bool) -> Animation {
    reduceMotion ? riseReduced.animation : rise.animation.delay(riseDelay)
  }

  static func travel(forward: Bool, reduceMotion: Bool) -> CGFloat {
    reduceMotion ? 0 : (forward ? stepTravel : -stepTravel)
  }
}
