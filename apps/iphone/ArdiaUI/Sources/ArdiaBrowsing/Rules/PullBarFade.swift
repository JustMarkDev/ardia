import ArdiaDesign
import CoreGraphics

nonisolated enum PullBarFade {
  static let glyphsFadeFrom: CGFloat = 8
  static let glyphsGoneAt: CGFloat = 44
  static let minReach: CGFloat = 80

  static func reach(pose: DeckTransitionPose) -> CGFloat {
    max(pose.pageFrame.maxY - pose.cardFrame.maxY, minReach)
  }

  static func rise(progress: CGFloat, pose: DeckTransitionPose?) -> CGFloat {
    guard let pose, progress.isFinite else { return 0 }
    return max(progress, 0) * reach(pose: pose)
  }

  static func glyphs(rise: CGFloat) -> Double {
    let share = (rise - glyphsFadeFrom) / (glyphsGoneAt - glyphsFadeFrom)
    return Double(1 - min(max(share, 0), 1))
  }

  static func glyphs(progress: CGFloat, pose: DeckTransitionPose?) -> Double {
    glyphs(rise: rise(progress: progress, pose: pose))
  }
}
