import CoreGraphics
import Foundation

nonisolated public enum SpacePaging {
  public static let activation: CGFloat = 12
  public static let verticalFail: CGFloat = 14
  public static let projection: CGFloat = 0.2
  public static let rubber: CGFloat = 0.55
  public static let rubberReach: CGFloat = 0.18
  public static let dotsHold: Duration = .milliseconds(700)
  public static let storeTimeout: Duration = .milliseconds(900)
  public static let neighbourCards = 4

  public static func offset(dx: CGFloat, index: Int, count: Int, width: CGFloat) -> CGFloat {
    let page = max(width, 1)
    let leadsBack = dx > 0 && index <= 0
    let leadsOn = dx < 0 && index >= count - 1
    if !leadsBack && !leadsOn { return max(min(dx, page), -page) }
    let reach = page * rubberReach
    return (dx < 0 ? -1 : 1) * reach * (1 - exp(-(abs(dx) * rubber) / reach))
  }

  public static func target(dx: CGFloat, velocity: CGFloat, index: Int, count: Int, width: CGFloat) -> Int {
    guard count > 1 else { return index }
    let projected = dx + velocity * projection
    let half = max(width, 1) / 2
    let step = projected <= -half ? 1 : projected >= half ? -1 : 0
    return min(max(index + step, 0), count - 1)
  }

  public static func aimed(dx: CGFloat, index: Int, count: Int, width: CGFloat) -> Int {
    target(dx: dx, velocity: 0, index: index, count: count, width: width)
  }

  public static func revealed(shift: CGFloat, width: CGFloat) -> CGFloat {
    min(abs(shift) / max(width, 1), 1)
  }
}
