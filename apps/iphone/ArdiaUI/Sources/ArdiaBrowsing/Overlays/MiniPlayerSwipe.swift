import ArdiaDesign
import CoreGraphics

nonisolated enum MiniPlayerSwipe {
  static let commitShare: CGFloat = 0.4
  static let fadeShare: CGFloat = 0.8
  static let tapQuiet: Double = 0.35

  static func dismisses(offset: CGFloat, velocity: CGFloat, width: CGFloat) -> Bool {
    guard width > 0 else { return false }
    let distance = width * commitShare
    return offset >= 0
      ? Fling.commits(translation: offset, velocity: velocity, distance: distance)
      : Fling.commits(translation: -offset, velocity: -velocity, distance: distance)
  }

  static func exit(offset: CGFloat, velocity: CGFloat, width: CGFloat) -> CGFloat {
    let leftward = Fling.projected(offset, velocity: velocity) < 0
    return leftward ? -width * 1.2 : width * 1.2
  }

  static func opacity(offset: CGFloat, width: CGFloat) -> Double {
    guard width > 0 else { return 1 }
    return Double(1 - min(abs(offset) / (width * fadeShare), 1))
  }

  static func allowsTap(swipedAt: Double?, now: Double) -> Bool {
    guard let swipedAt else { return true }
    return now - swipedAt > tapQuiet
  }
}
