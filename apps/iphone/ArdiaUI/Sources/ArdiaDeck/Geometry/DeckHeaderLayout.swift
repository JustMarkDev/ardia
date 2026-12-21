import ArdiaDesign
import CoreGraphics

nonisolated public struct DeckHeaderLayout: Hashable, Sendable {
  public static let inset = Spacing.page
  public static let trailing = Spacing.tight
  public static let titleHidden: CGFloat = 36
  public static let titleShown: CGFloat = 48
  public static let iconFade: CGFloat = 12
  public static let closeSize: CGFloat = 22
  public static let closeHit = HitTarget.minimum
  public static let closeGap: CGFloat = 6
  public static let closeShownFrom: CGFloat = 112

  public static func arrival(pull progress: CGFloat) -> CGFloat {
    min(max((progress - 0.6) / 0.35, 0), 1)
  }

  public static func departure(open progress: CGFloat) -> CGFloat {
    min(max((progress - 0.3) / 0.65, 0), 1)
  }
  public static let icon: CGFloat = 16
  public static let iconSpacing: CGFloat = 6
  public static let height: CGFloat = 20
  public static let maxFontScale = DynamicTypeCap.chrome
  public static let trailingFade: CGFloat = 14

  public let left: CGFloat
  public let available: CGFloat

  public init(cardLeft: CGFloat, visible: CGFloat) {
    left = cardLeft + Self.inset
    available = max(visible - Self.inset - Self.trailing, 0)
  }

  public func shifted(by dx: CGFloat) -> DeckHeaderLayout {
    DeckHeaderLayout(cardLeft: left - Self.inset + dx, visible: available + Self.inset + Self.trailing)
  }

  public var closeReveal: CGFloat {
    min(max((available - Self.closeShownFrom) / Self.iconFade + 1, 0), 1)
  }

  public var closeReserve: CGFloat { (Self.closeSize + Self.closeGap) * closeReveal }

  public var iconReveal: CGFloat { min(max((available - Self.icon) / Self.iconFade, 0), 1) }

  public var titleReveal: CGFloat {
    min(max((available - Self.icon - Self.iconSpacing - Self.titleHidden) / (Self.titleShown - Self.titleHidden), 0), 1)
  }

  public var closeCenterX: CGFloat { left + available - Self.closeSize / 2 }

  public var titleWidth: CGFloat { max(available - Self.icon - Self.iconSpacing - closeReserve, 0) }

  public static func liftFade(_ lift: CGFloat) -> CGFloat {
    min(max(1 + lift / DeckGeometry.liftFade, 0), 1)
  }
}

extension DeckGeometry {
  public func header(_ relative: CGFloat, isLast: Bool) -> DeckHeaderLayout {
    let frame = cardFrame(relative)
    return DeckHeaderLayout(cardLeft: frame.minX, visible: visibleWidth(relative, isLast: isLast))
  }

  func closeIndex(at point: CGPoint, count: Int, scroll: CGFloat, offset: (Int) -> CGFloat = { _ in 0 }) -> Int? {
    guard count > 0 else { return nil }
    let index = Self.focusedIndex(scroll: scroll, count: count)
    return closeHit(CGFloat(index) - scroll + offset(index), isLast: index == count - 1, at: point) ? index : nil
  }

  public func closeHit(_ relative: CGFloat, isLast: Bool, at point: CGPoint, lift: CGFloat = 0) -> Bool {
    guard DeckHeaderLayout.liftFade(lift) > 0 else { return false }
    let header = header(relative, isLast: isLast)
    guard header.closeReveal > 0 else { return false }
    let frame = cardFrame(relative, lift: lift)
    let centerY = frame.minY - Self.headerGap - DeckHeaderLayout.height / 2
    let half = DeckHeaderLayout.closeHit / 2
    return abs(point.x - header.closeCenterX) <= half && abs(point.y - centerY) <= half
  }
}
