import ArdiaDesign
import CoreGraphics

public struct DeckFlying: Identifiable {
  public let tab: DeckTab
  public let relative: CGFloat
  public let offset: SpringAnimator

  public var id: String { tab.id }
}
