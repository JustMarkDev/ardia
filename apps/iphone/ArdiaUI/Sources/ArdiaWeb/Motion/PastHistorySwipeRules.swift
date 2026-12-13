import Foundation

nonisolated public struct PastHistorySwipeRules: Hashable, Sendable {
  public enum Decision: Hashable, Sendable {
    case undecided
    case swipe
    case refuse
  }

  public static let edgeWidth = 24.0
  public static let decideAfter = 10.0
  public static let horizontalRatio = 1.6
  public static let commitAt = 75.0
  public static let hysteresis = 12.0
  public static let flickDistance = 50.0
  public static let flickSpeed = 600.0
  public static let parallax = 0.33
  public static let shade = 0.12

  public static func startsAtEdge(x: Double) -> Bool { x >= 0 && x <= edgeWidth }

  public static func decide(dx: Double, dy: Double) -> Decision {
    guard max(abs(dx), abs(dy)) >= decideAfter else { return .undecided }
    return dx > 0 && abs(dx) > horizontalRatio * abs(dy) ? .swipe : .refuse
  }

  public static func isArmed(distance: Double, wasArmed: Bool) -> Bool {
    wasArmed ? distance >= commitAt - hysteresis : distance >= commitAt
  }

  public static func commits(distance: Double, velocity: Double, wasArmed: Bool) -> Bool {
    if distance > flickDistance && velocity > flickSpeed { return true }
    return isArmed(distance: distance, wasArmed: wasArmed) && velocity > -50
  }

  public static func progress(distance: Double, width: Double) -> Double {
    guard width > 0 else { return 0 }
    return min(max(distance / width, 0), 1)
  }
}
