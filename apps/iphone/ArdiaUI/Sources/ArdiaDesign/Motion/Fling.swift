import CoreGraphics

nonisolated public enum Fling {
  public static let projectionFactor: CGFloat = 0.499
  public static let rubber: CGFloat = 0.55

  public static func projected(_ translation: CGFloat, velocity: CGFloat) -> CGFloat {
    guard translation.isFinite else { return 0 }
    guard velocity.isFinite else { return translation }
    return translation + velocity * projectionFactor
  }

  public static func commits(translation: CGFloat, velocity: CGFloat, distance: CGFloat) -> Bool {
    guard distance > 0 else { return false }
    return projected(translation, velocity: velocity) >= distance
  }

  public static func resisted(_ overshoot: CGFloat, dimension: CGFloat) -> CGFloat {
    guard overshoot.isFinite, dimension > 0, overshoot != 0 else { return 0 }
    let magnitude = (1 - 1 / (abs(overshoot) * rubber / dimension + 1)) * dimension
    return overshoot < 0 ? -magnitude : magnitude
  }

  public static func follow(_ translation: CGFloat, dimension: CGFloat) -> CGFloat {
    translation >= 0 ? translation : resisted(translation, dimension: dimension)
  }
}
