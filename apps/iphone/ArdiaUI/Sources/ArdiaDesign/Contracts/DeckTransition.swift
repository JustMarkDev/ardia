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

  public func corner(at progress: CGFloat) -> CGFloat {
    let t = progress.isFinite ? progress : 0
    return max(pageCorner + (cardCorner - pageCorner) * t, 0)
  }

  public func scale(at progress: CGFloat) -> CGFloat {
    guard pageFrame.width > 0 else { return 1 }
    return frame(at: progress).width / pageFrame.width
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
  public static let landTravel: CGFloat = 90
  public static let hysteresis: CGFloat = 12
  public static let projection: CGFloat = 0.2
  public static let downVeto: CGFloat = 250

  public static func isArmed(travel: CGFloat, wasArmed: Bool) -> Bool {
    travel >= (wasArmed ? landTravel - hysteresis : landTravel)
  }

  public static func projected(travel: CGFloat, velocityY: CGFloat) -> CGFloat {
    let velocity = velocityY.isFinite ? velocityY : 0
    return max(travel, 0) - velocity * projection
  }

  public static func lands(travel: CGFloat, velocityY: CGFloat, wasArmed: Bool = false) -> Bool {
    if velocityY >= downVeto { return false }
    if isArmed(travel: travel, wasArmed: wasArmed) { return true }
    return projected(travel: travel, velocityY: velocityY) >= landTravel
  }
}

@MainActor
public protocol DeckTransition: AnyObject, Observable {
  var phase: DeckTransitionPhase { get }
  var progress: CGFloat { get }
  var pose: DeckTransitionPose? { get }
  var isArmed: Bool { get }
  var reduceMotion: Bool { get set }

  func beginPull(tabID: String, pageFrame: CGRect, pageCorner: CGFloat)
  func updatePull(travel: CGFloat, velocity: CGFloat)
  @discardableResult func endPull(travel: CGFloat, velocity: CGFloat) -> DeckTransitionOutcome
  func cancelPull()
  func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat)
  func finish()
}

nonisolated extension EnvironmentValues {
  @Entry public var deckTransition: (any DeckTransition)?
}
