import ArdiaDesign
import CoreGraphics

public struct DeckFlying: Identifiable {
  public let tab: DeckTab
  public let relative: CGFloat
  public let isLast: Bool
  public let zIndex: Double
  public let offset: SpringAnimator

  public var id: String { tab.id }
}

public struct DeckMountedCard: Identifiable {
  public let index: Int
  public let tab: DeckTab

  public var id: String { tab.id }
}
