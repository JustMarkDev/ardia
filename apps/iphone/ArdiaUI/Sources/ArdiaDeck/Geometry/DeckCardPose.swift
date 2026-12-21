import CoreGraphics

nonisolated public struct DeckCardPose: Hashable, Sendable {
  public let frame: CGRect
  public let scale: CGFloat
  public let header: DeckHeaderLayout
  public let headerScale: CGFloat

  public var headerBottom: CGFloat { frame.minY - DeckGeometry.headerGap * headerScale }
}

nonisolated public struct DeckCardTuck: Hashable, Sendable {
  public let behind: CGFloat
  public let reveal: CGFloat

  public init(behind: CGFloat, reveal: CGFloat) {
    self.behind = behind
    self.reveal = reveal
  }
}

nonisolated public struct DeckHeaderCover: Hashable, Sendable {
  public let relative: CGFloat
  public let lift: CGFloat

  public init(relative: CGFloat, lift: CGFloat = 0) {
    self.relative = relative
    self.lift = lift
  }
}

extension DeckGeometry {
  public static func restingCovers(_ relative: CGFloat, isLast: Bool) -> [DeckHeaderCover] {
    isLast ? [] : [DeckHeaderCover(relative: relative + 1)]
  }

  public func visibleWidth(_ relative: CGFloat, covers: [DeckHeaderCover]) -> CGFloat {
    let left = leading(relative)
    let shown = covers.reduce(cardWidth) { shown, cover in
      let covered = min(cardWidth, max(0, leading(cover.relative) - left))
      return min(shown, cardWidth - (cardWidth - covered) * DeckHeaderLayout.liftFade(cover.lift))
    }
    return min(shown, max(0, width - left))
  }

  public func header(_ relative: CGFloat, covers: [DeckHeaderCover]) -> DeckHeaderLayout {
    DeckHeaderLayout(cardLeft: cardFrame(relative).minX, visible: visibleWidth(relative, covers: covers))
  }

  public func cardPose(_ relative: CGFloat, isLast: Bool, lift: CGFloat = 0, slide: CGFloat = 0, tuck: DeckCardTuck? = nil, press: CGFloat = 1) -> DeckCardPose {
    cardPose(relative, covers: Self.restingCovers(relative, isLast: isLast), lift: lift, slide: slide, tuck: tuck, press: press)
  }

  public func cardPose(_ relative: CGFloat, covers: [DeckHeaderCover], lift: CGFloat = 0, slide: CGFloat = 0, tuck: DeckCardTuck? = nil, press: CGFloat = 1) -> DeckCardPose {
    let resting = cardFrame(relative, lift: lift)
    let slot = resting.offsetBy(dx: slide, dy: 0)
    let slotScale = pileScale(relative)
    let tucked = tuck.map { tuck in
      DeckPull.tuck(behind: cardFrame(tuck.behind).offsetBy(dx: slide, dy: 0), slot: slot, slotScale: slotScale, reveal: tuck.reveal)
    }
    let scale = tucked?.scale ?? slotScale
    let placed = tucked.map { tucked in
      CGRect(
        x: tucked.center.x - cardWidth * tucked.scale / 2,
        y: tucked.center.y - cardHeight * tucked.scale / 2,
        width: cardWidth * tucked.scale,
        height: cardHeight * tucked.scale
      )
    } ?? slot
    let frame = DeckPull.pressed(placed, scale: press)
    return DeckCardPose(
      frame: frame,
      scale: scale * press,
      header: header(relative, covers: covers).shifted(by: frame.minX - resting.minX + DeckHeaderLayout.inset * (press - 1)),
      headerScale: press
    )
  }
}
