import ArdiaDesign
import CoreGraphics
import Foundation

nonisolated public enum DeckPull {
  public static let minReach: CGFloat = 80
  public static let travelShare: CGFloat = 0.34
  public static let overshoot: CGFloat = 0.35
  public static let maxSpeed: CGFloat = 14
  public static let tuckScale: CGFloat = 0.8
  public static let staggerDelay: Double = 0.016
  public static let staggerReach = 4

  public static let follow = SpringToken(response: 0.12, damping: 1)
  public static let land = SpringToken(response: 0.28, damping: 0.92)
  public static let back = SpringToken(response: 0.28, damping: 1)
  public static let hurry = SpringToken(response: 0.07, damping: 1)
  public static let open = SpringToken(response: 0.38, damping: 0.95)
  public static let openLaunch: Double = 4
  public static let holdRelease: CGFloat = 600
  public static let holdStretch: CGFloat = 96
  public static let settle = SpringToken(response: 0.24, damping: 1)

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

  public static func landingVelocity(shrink: CGFloat, velocity: CGFloat) -> CGFloat {
    let reach = CGFloat(land.angularFrequency) * (1 - shrink)
    return reach >= 0 ? min(velocity, reach) : max(velocity, reach)
  }

  public static func underlay(covers: [DeckTransitionCover]) -> CGRect? {
    guard let first = covers.first else { return nil }
    return covers.dropFirst().reduce(first.frame) { $0.union($1.frame) }
  }

  public static func coverSlide(progress: CGFloat, width: CGFloat) -> CGFloat {
    (1 - min(max(progress, 0), 1)) * width
  }

  public static func pressed(_ frame: CGRect, scale: CGFloat) -> CGRect {
    guard scale != 1 else { return frame }
    let width = frame.width * scale
    let height = frame.height * scale
    return CGRect(x: frame.midX - width / 2, y: frame.midY - height / 2, width: width, height: height)
  }

  public static func hold(travel: CGFloat, target: Target) -> CGFloat {
    let tracked = max(travel, 0)
    let past = max(tracked - target.reach, 0)
    let risen = min(tracked, target.reach) + holdStretch * (1 - 1 / (past / holdStretch + 1))
    return target.reach * shrink(travel: tracked, pull: target.pull) - risen
  }

  public static func resistance(shrink: CGFloat) -> CGFloat {
    guard shrink > 1 else { return 1 }
    return min(max(1 - (shrink - 1) / overshoot, 0), 1)
  }

  public static func barLift(progress: CGFloat, reach: CGFloat, rise: CGFloat) -> CGFloat {
    max(progress, 0) * (reach + rise)
  }

  public static func staggered(_ reveal: CGFloat, distance: Int) -> CGFloat {
    let lag = staggerLag(distance: distance)
    return max((reveal - lag) / (1 - lag), 0)
  }

  static func staggerLag(distance: Int) -> CGFloat {
    let travel = land.angularFrequency * staggerDelay * Double(min(max(distance, 0), staggerReach))
    return CGFloat(1 - exp(-travel) * (1 + travel))
  }

  public static func tuck(behind: CGRect, slot: CGRect, slotScale: CGFloat, reveal: CGFloat) -> (center: CGPoint, scale: CGFloat) {
    let out = min(max(reveal, 0), 1)
    let center = CGPoint(
      x: behind.midX + (slot.midX - behind.midX) * out,
      y: behind.midY + (slot.midY - behind.midY) * out
    )
    return (center, tuckScale + (slotScale - tuckScale) * out)
  }
}
