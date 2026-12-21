import SwiftUI

nonisolated public struct DeckTransitionPose: Hashable, Sendable {
  public let pageFrame: CGRect
  public let cardFrame: CGRect
  public let pageCorner: CGFloat
  public let cardCorner: CGFloat

  public init(pageFrame: CGRect, cardFrame: CGRect, pageCorner: CGFloat, cardCorner: CGFloat) {
    self.pageFrame = pageFrame
    self.cardFrame = cardFrame
    self.pageCorner = pageCorner
    self.cardCorner = cardCorner
  }

  public func frame(at progress: CGFloat) -> CGRect {
    let t = progress.isFinite ? progress : 0
    return CGRect(
      x: pageFrame.minX + (cardFrame.minX - pageFrame.minX) * t,
      y: pageFrame.minY + (cardFrame.minY - pageFrame.minY) * t,
      width: max(pageFrame.width + (cardFrame.width - pageFrame.width) * t, 0),
      height: max(pageFrame.height + (cardFrame.height - pageFrame.height) * t, 0)
    )
  }

  public func corner(at _: CGFloat) -> CGFloat {
    max(cardCorner, 0)
  }

  public func scale(at progress: CGFloat) -> CGFloat {
    guard pageFrame.width > 0 else { return 1 }
    return frame(at: progress).width / pageFrame.width
  }
}

nonisolated public struct DeckTransitionCover: Hashable, Sendable {
  public let frame: CGRect
  public let corner: CGFloat

  public init(frame: CGRect, corner: CGFloat) {
    self.frame = frame
    self.corner = corner
  }
}

nonisolated public enum DeckTransitionPhase: Hashable, Sendable {
  case idle
  case pulling(tabID: String)
  case landingInDeck(tabID: String)
  case returningToPage(tabID: String)
  case openingCard(tabID: String)
}

nonisolated public enum DeckTransitionOutcome: Hashable, Sendable {
  case deck
  case page
}

nonisolated public enum DeckPullDecision {
  public static let landTravel: CGFloat = 96
  public static let hysteresis: CGFloat = 12
  public static let downVeto: CGFloat = 250
  public static let flickTravel: CGFloat = 32
  public static let projectionTime: CGFloat = 0.15

  public static func projected(travel: CGFloat, velocityY: CGFloat) -> CGFloat {
    travel - velocityY * projectionTime
  }

  public static func travel(finger: CGFloat) -> CGFloat {
    max(finger, 0)
  }

  public static let pauseTravel: CGFloat = 40
  public static let pauseSlop: CGFloat = 6
  public static let pauseHold: Duration = .milliseconds(100)
  public static let pausedDownVeto: CGFloat = 120

  public static func isArmed(travel: CGFloat, wasArmed: Bool, paused: Bool = false) -> Bool {
    if paused, travel >= pauseTravel - hysteresis { return true }
    return travel >= (wasArmed ? landTravel - hysteresis : landTravel)
  }

  public static func pauseArms(travel: CGFloat) -> Bool {
    travel >= pauseTravel
  }

  public static func releaseLands(travel: CGFloat, velocityY: CGFloat, armed: Bool) -> Bool {
    let velocity = velocityY.isFinite ? velocityY : 0
    if armed, velocity < pausedDownVeto { return true }
    return lands(travel: travel, velocityY: velocity)
  }

  public static func lands(travel: CGFloat, velocityY: CGFloat) -> Bool {
    let velocity = velocityY.isFinite ? velocityY : 0
    if velocity >= downVeto { return false }
    if travel >= landTravel { return true }
    return travel >= flickTravel && projected(travel: travel, velocityY: velocity) >= landTravel
  }
}

nonisolated public enum DeckPullBar {
  public static let glyphsFadeFrom: CGFloat = 8
  public static let glyphsGoneAt: CGFloat = 44
  public static let ghostsFrom: CGFloat = 36
  public static let ghostsWholeAt: CGFloat = 66
  public static let clearance: CGFloat = 4
  public static let returnSlack: CGFloat = 8

  public static func glyphs(lift: CGFloat) -> CGFloat {
    1 - min(max((lift - glyphsFadeFrom) / (glyphsGoneAt - glyphsFadeFrom), 0), 1)
  }

  public static func ghosts(lift: CGFloat) -> CGFloat {
    min(max((lift - ghostsFrom) / (ghostsWholeAt - ghostsFrom), 0), 1)
  }

  public static func clears(lift: CGFloat, barTop: CGFloat, cleared: Bool) -> Bool {
    let clear = barTop + clearance
    return lift >= (cleared ? clear - returnSlack : clear)
  }

}

nonisolated public struct DeckPullBarState: Hashable, Sendable {
  public let lift: CGFloat
  public let handed: Bool
  public let spaces: Bool

  public init(lift: CGFloat, handed: Bool, spaces: Bool) {
    self.lift = lift
    self.handed = handed
    self.spaces = spaces
  }

  public var glyphs: CGFloat { DeckPullBar.glyphs(lift: lift) }
  public var ghosts: CGFloat { DeckPullBar.ghosts(lift: lift) }
}

@MainActor
public protocol DeckTransition: AnyObject, Observable {
  var phase: DeckTransitionPhase { get }
  var progress: CGFloat { get }
  var pose: DeckTransitionPose? { get }
  var isArmed: Bool { get }
  var bar: DeckPullBarState? { get }
  var covers: [DeckTransitionCover] { get }
  var reduceMotion: Bool { get set }

  func beginPull(tabID: String, pageFrame: CGRect, pageCorner: CGFloat)
  func updatePull(travel: CGFloat, velocity: CGFloat)
  func updateDrift(_ dx: CGFloat, velocity: CGFloat)
  @discardableResult func endPull(travel: CGFloat, velocity: CGFloat) -> DeckTransitionOutcome
  func cancelPull()
  func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat)
  func finish()
}

nonisolated extension EnvironmentValues {
  @Entry public var deckTransition: (any DeckTransition)?
}
