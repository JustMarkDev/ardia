import CoreGraphics
import SwiftUI

nonisolated public enum DuoMetrics {
  public static let cardInset: CGFloat = 11
  public static let cardTop: CGFloat = 33
  public static let cardBottom: CGFloat = 9
  public static let cardBelowStatus: CGFloat = 4
  public static let cardIntoHomeIndicator: CGFloat = 20
  public static let cardRadius: CGFloat = Radius.card
  public static let cardMinHeight: CGFloat = 120
  public static let toolbarInset: CGFloat = 8
  public static let toolbarTop: CGFloat = 9
  public static let toolbarButton: CGFloat = 45
  public static let toolbarGap: CGFloat = 7
  public static let toolbarGlyph: CGFloat = 18
  public static let toolbarClearance: CGFloat = toolbarTop * 2 + toolbarButton
  public static let addressHeight: CGFloat = 44
  public static let addressLead: CGFloat = 16
  public static let addressTrail: CGFloat = 20
  public static let addressSidebarInset: CGFloat = 8
  public static let addressGap: CGFloat = 10
  public static let addressSidebarButton: CGFloat = 30
  public static let sidebarGlyph: CGFloat = 17
  public static let sidebarWidth: CGFloat = 260
  public static let sidebarRadius: CGFloat = Radius.card
  public static let sidebarPadding: CGFloat = 10
  public static let sidebarHeaderHeight: CGFloat = 50
  public static let sidebarHeaderTop: CGFloat = 25
  public static let sidebarHeaderLead: CGFloat = 14
  public static let sidebarHeaderGap: CGFloat = 4
  public static let sidebarFieldHeight: CGFloat = 43
  public static let sidebarFieldPadding: CGFloat = 18
  public static let sidebarRowHeight: CGFloat = 41
  public static let sidebarRowPitch: CGFloat = 46
  public static let sidebarRowRadius: CGFloat = 11
  public static let sidebarRowLead: CGFloat = 13
  public static let sidebarRowIcon: CGFloat = 18
  public static let sidebarRowGap: CGFloat = 12
  public static let sidebarRowClose: CGFloat = 44
  public static let sidebarCloseGlyph: CGFloat = 13
  public static let sidebarPlusGlyph: CGFloat = 16
  public static let sidebarHeadingLead: CGFloat = 13 + 6
  public static let sidebarHeadingTop: CGFloat = 10 + 6
  public static let sidebarHeadingBottom: CGFloat = 4
  public static let sidebarTilesPerRow = 2
  public static let sidebarPinLimit = 12
  public static let sidebarTileHeight: CGFloat = 56
  public static let sidebarTileIcon: CGFloat = 24
  public static let sidebarTileGap: CGFloat = 8
  public static let sidebarDotsTop: CGFloat = 8
  public static let sidebarDotsBottom: CGFloat = 26
  public static let sidebarDot: CGFloat = 6
  public static let hitTarget: CGFloat = HitTarget.minimum
  public static let panelTop: CGFloat = 16
  public static let commandTop: CGFloat = 127
  public static let commandMaxHeight: CGFloat = 484
  public static let commandAboveKeyboard: CGFloat = 24
  public static let commandRestScale: CGFloat = 0.96
  public static let pageDim: Double = 0.12
  public static let canvasRadius: CGFloat = 40
  public static let pageCornerRange: ClosedRange<CGFloat> = 0...24

  public struct CardEdge: Hashable, Sendable {
    public var bordered: Bool
    public var radius: CGFloat

    public init(bordered: Bool, radius: CGFloat) {
      self.bordered = bordered
      self.radius = radius
    }
  }

  public static let splitCardEdge = CardEdge(bordered: true, radius: cardRadius)

  public static func clampPageCornerRadius(_ radius: Double) -> CGFloat {
    guard radius.isFinite else { return cardRadius }
    return min(max(CGFloat(radius.rounded()), pageCornerRange.lowerBound), pageCornerRange.upperBound)
  }

  public static func wideCardEdge(pageBorder: Bool, cornerRadius: Double) -> CardEdge {
    pageBorder ? CardEdge(bordered: true, radius: clampPageCornerRadius(cornerRadius)) : CardEdge(bordered: false, radius: 0)
  }

  public static func cardTop(safeTop: CGFloat) -> CGFloat {
    max(cardTop, safeTop + cardBelowStatus)
  }

  public static func cardBottom(safeBottom: CGFloat) -> CGFloat {
    max(cardBottom, safeBottom - cardIntoHomeIndicator)
  }

  public static func wideCardFrame(screen: CGSize, insets: EdgeInsets, bordered: Bool = true) -> CGRect {
    guard bordered else {
      return CGRect(x: insets.leading, y: insets.top, width: screen.width - insets.leading - insets.trailing, height: screen.height - insets.top)
    }
    let y = cardTop(safeTop: insets.top)
    return CGRect(
      x: cardInset + insets.leading,
      y: y,
      width: screen.width - cardInset * 2 - insets.leading - insets.trailing,
      height: screen.height - y - cardBottom(safeBottom: insets.bottom)
    )
  }

  public static func splitCardFrame(width: CGFloat, insets: EdgeInsets, fold: ScreenLayout.Fold) -> CGRect {
    let y = cardTop(safeTop: insets.top)
    return CGRect(
      x: cardInset + insets.leading,
      y: y,
      width: max(width - cardInset * 2 - insets.leading - insets.trailing, 0),
      height: max(fold.top - y - cardInset, cardMinHeight)
    )
  }

  public static func toolbarFrame(card: CGRect) -> CGRect {
    CGRect(x: card.minX, y: card.minY + toolbarTop, width: card.width, height: toolbarButton)
  }

  public struct ToolbarLayout: Hashable, Sendable {
    public var leadingEnd: CGFloat
    public var trailingStart: CGFloat
    public var addressCenterX: CGFloat
    public var addressMaxWidth: CGFloat
  }

  public static func toolbarLayout(width: CGFloat) -> ToolbarLayout {
    let leadingEnd = toolbarInset + 3 * toolbarButton + 2 * toolbarGap
    let trailingStart = width - toolbarInset - 2 * toolbarButton - toolbarGap
    let slack = 3 * toolbarGap
    return ToolbarLayout(
      leadingEnd: leadingEnd,
      trailingStart: trailingStart,
      addressCenterX: (leadingEnd + trailingStart) / 2,
      addressMaxWidth: max(trailingStart - leadingEnd - 2 * slack, 0)
    )
  }

  public static func sidebarFrame(screen: CGSize, insets: EdgeInsets) -> CGRect {
    CGRect(
      x: cardInset + insets.leading,
      y: cardInset,
      width: min(sidebarWidth, screen.width),
      height: screen.height - cardInset - cardBottom(safeBottom: insets.bottom)
    )
  }

  public static func splitPanelFrame(screen: CGSize, fold: ScreenLayout.Fold) -> CGRect {
    CGRect(x: 0, y: fold.bottom, width: screen.width, height: max(screen.height - fold.bottom, 0))
  }

  public struct CommandBarPlacement: Hashable, Sendable {
    public var top: CGFloat
    public var left: CGFloat
    public var width: CGFloat
    public var maxHeight: CGFloat

    public init(top: CGFloat, left: CGFloat, width: CGFloat, maxHeight: CGFloat) {
      self.top = top
      self.left = left
      self.width = width
      self.maxHeight = maxHeight
    }
  }

  public static func commandBarIgnoredEdges(in space: ScreenSpace) -> Edge.Set {
    let insets = space.safeInsets
    guard space.isDuo else { return .top }
    if insets.leading > 0 && insets.trailing == 0 { return [.top, .leading] }
    if insets.trailing > 0 && insets.leading == 0 { return [.top, .trailing] }
    return .top
  }

  public static func commandBarPlacement(availableWidth: CGFloat, safeTop: CGFloat, keyboardTop: CGFloat, stageTop: CGFloat = 0) -> CommandBarPlacement {
    let top = cardTop(safeTop: safeTop) + commandTop - stageTop
    return CommandBarPlacement(
      top: top,
      left: Spacing.page,
      width: max(availableWidth - Spacing.page * 2, 0),
      maxHeight: max(min(commandMaxHeight, keyboardTop - top - commandAboveKeyboard), 0)
    )
  }

  public static func commandBarKeyboardTop(height: CGFloat, lift: CGFloat) -> CGFloat {
    height - lift
  }

  public struct Rise: Hashable, Sendable {
    public var opacity: Double
    public var scale: CGFloat

    public init(opacity: Double, scale: CGFloat) {
      self.opacity = opacity
      self.scale = scale
    }
  }

  public static func commandBarRise(_ rise: CGFloat, reduceMotion: Bool) -> Rise {
    let shown = min(max(rise, 0), 1)
    return Rise(opacity: Double(shown), scale: reduceMotion ? 1 : commandRestScale + (1 - commandRestScale) * shown)
  }
}

nonisolated public enum DuoInk {
  public static let pageDim = Color.black.opacity(DuoMetrics.pageDim)
  public static let cardShadowOpacity: Double = 0.14
  public static let cardShadowRadius: CGFloat = 10
  public static let cardShadowDrop: CGFloat = 2
  public static let sidebarShadowOpacity: Double = 0.18
  public static let sidebarShadowRadius: CGFloat = 24
  public static let canvasBack = Color.black

  public static func cardShadow(dark: Bool) -> Color {
    Color.black.opacity(dark ? cardShadowOpacity * 2 : cardShadowOpacity)
  }

  public static func sidebarShadow(dark: Bool) -> Color {
    Color.black.opacity(dark ? sidebarShadowOpacity * 2 : sidebarShadowOpacity)
  }

  public static func rowSelection(dark: Bool) -> Color {
    Color.primary.opacity(dark ? 0.16 : 0.08)
  }
}

nonisolated extension EnvironmentValues {
  @Entry public var duoPageEdge = DuoMetrics.CardEdge(bordered: true, radius: DuoMetrics.cardRadius)
}
