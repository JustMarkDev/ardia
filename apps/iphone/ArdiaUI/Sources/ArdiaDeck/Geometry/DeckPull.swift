import ArdiaDesign
import CoreGraphics
import Foundation

nonisolated public enum DeckPull {
  public static let minReach: CGFloat = 80
  public static let travelShare: CGFloat = 0.34
  public static let overshoot: CGFloat = 0.35
  public static let maxSpeed: CGFloat = 14
  public static let followResponse: Double = 0.12
  public static let follow = SpringToken(response: followResponse, damping: 1)

  public struct Target: Hashable, Sendable {
    public let screen: CGSize
    public let card: CGRect
    public let corner: CGFloat
    public let screenCorner: CGFloat
    public let reach: CGFloat
    public let pull: CGFloat

    public init(screen: CGSize, card: CGRect, corner: CGFloat, screenCorner: CGFloat) {
      self.screen = screen
      self.card = card
      self.corner = corner
      self.screenCorner = screenCorner
      reach = max(screen.height - card.maxY, DeckPull.minReach)
      pull = max(reach, screen.height * DeckPull.travelShare)
    }
  }

  public static func shrink(travel: CGFloat, pull: CGFloat) -> CGFloat {
    let raw = max(travel, 0) / max(pull, 1)
    if raw <= 1 { return raw }
    return 1 + overshoot * (1 - exp(-(raw - 1) / overshoot))
  }

  public static func travel(forShrink shrink: CGFloat, pull: CGFloat) -> CGFloat {
    let share = max(shrink, 0)
    if share <= 1 { return share * pull }
    let limit = min((share - 1) / overshoot, 0.999)
    return pull * (1 - overshoot * log(1 - limit))
  }

  public static func speed(velocityY: CGFloat, pull: CGFloat) -> CGFloat {
    min(max(-velocityY / max(pull, 1), -maxSpeed), maxSpeed)
  }

  public static func rise(shrink: CGFloat, reach: CGFloat) -> CGFloat {
    max(shrink - 1, 0) * reach
  }
}
