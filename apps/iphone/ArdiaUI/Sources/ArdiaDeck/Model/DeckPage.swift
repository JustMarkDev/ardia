import ArdiaDesign
import CoreGraphics

nonisolated public struct DeckPageKey: Hashable, Sendable {
  public let side: DeckSide
  public let spaceID: String?

  public init(side: DeckSide, spaceID: String?) {
    self.side = side
    self.spaceID = side.isIncognito ? nil : spaceID
  }
}

nonisolated public struct DeckLeavingPage: Hashable, Sendable {
  public let key: DeckPageKey
  public let tabs: [DeckTab]
  public let scroll: CGFloat
  public let offsets: [String: CGFloat]
  public let gridContentTop: CGFloat
  public let look: SpaceLook?
  public let hasGroups: Bool
  public let placement: CGFloat

  public init(
    key: DeckPageKey, tabs: [DeckTab], scroll: CGFloat, offsets: [String: CGFloat] = [:], gridContentTop: CGFloat, look: SpaceLook?,
    hasGroups: Bool, placement: CGFloat
  ) {
    self.key = key
    self.tabs = tabs
    self.scroll = scroll
    self.offsets = offsets
    self.gridContentTop = gridContentTop
    self.look = look
    self.hasGroups = hasGroups
    self.placement = placement
  }

  public var isIncognito: Bool { key.side.isIncognito }
}

nonisolated public enum DeckPageSlide {
  public static func start(shift: CGFloat, placement: CGFloat, width: CGFloat) -> CGFloat {
    shift - placement * max(width, 1)
  }
}
