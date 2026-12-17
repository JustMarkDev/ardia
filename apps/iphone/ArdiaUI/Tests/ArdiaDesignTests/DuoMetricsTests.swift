import ArdiaDesign
import CoreGraphics
import SwiftUI
import Testing

struct DuoMetricsTests {
  private static let portrait = (screen: CGSize(width: 669, height: 951), insets: EdgeInsets(top: 59, leading: 0, bottom: 34, trailing: 0))
  private static let landscape = (screen: CGSize(width: 951, height: 669), insets: EdgeInsets(top: 0, leading: 59, bottom: 21, trailing: 59))
  private static let iPadPro11 = (screen: CGSize(width: 1210, height: 834), insets: EdgeInsets(top: 24, leading: 0, bottom: 20, trailing: 0))

  @Test func `the page clearance is the toolbar plus 9 above and below`() {
    #expect(DuoMetrics.toolbarClearance == 63)
    #expect(DuoMetrics.sidebarWidth == 260)
    #expect(DuoMetrics.cardRadius == Radius.card)
    #expect(DuoMetrics.commandMaxHeight == 484)
  }

  @Test func `the card sits 33 down or 4 under the status bar and leaves 9 or the home indicator less 20 below`() {
    #expect(DuoMetrics.cardTop(safeTop: 0) == 33)
    #expect(DuoMetrics.cardTop(safeTop: 59) == 63)
    #expect(DuoMetrics.cardBottom(safeBottom: 0) == 9)
    #expect(DuoMetrics.cardBottom(safeBottom: 21) == 9)
    #expect(DuoMetrics.cardBottom(safeBottom: 34) == 14)
  }

  @Test func `an open Duo upright gets a 647 by 874 card, the toolbar at 72 and a 260 by 926 sidebar`() {
    let (screen, insets) = Self.portrait
    let card = DuoMetrics.wideCardFrame(screen: screen, insets: insets)
    #expect(card == CGRect(x: 11, y: 63, width: 647, height: 874))
    #expect(DuoMetrics.toolbarFrame(card: card) == CGRect(x: 11, y: 72, width: 647, height: 45))
    #expect(DuoMetrics.sidebarFrame(screen: screen, insets: insets) == CGRect(x: 11, y: 11, width: 260, height: 926))
  }

  @Test func `on its side the card pads by the side insets`() {
    let (screen, insets) = Self.landscape
    let card = DuoMetrics.wideCardFrame(screen: screen, insets: insets)
    #expect(card == CGRect(x: 70, y: 33, width: 811, height: 627))
    #expect(DuoMetrics.toolbarFrame(card: card) == CGRect(x: 70, y: 42, width: 811, height: 45))
    #expect(DuoMetrics.sidebarFrame(screen: screen, insets: insets) == CGRect(x: 70, y: 11, width: 260, height: 649))
  }

  @Test func `the open Duo's lopsided strip keeps the card inside the safe width`() {
    let screen = CGSize(width: 951, height: 669)
    let insets = EdgeInsets(top: 0, leading: 0, bottom: 34, trailing: 84)
    let card = DuoMetrics.wideCardFrame(screen: screen, insets: insets)
    #expect(card == CGRect(x: 11, y: 33, width: 845, height: 622))
    #expect(card.maxX == screen.width - insets.trailing - DuoMetrics.cardInset)
  }

  @Test func `the toolbar centres the address between reload and share`() {
    let bar = DuoMetrics.toolbarLayout(width: 647)
    #expect(bar.leadingEnd == 157)
    #expect(bar.trailingStart == 542)
    #expect(bar.addressCenterX == 349.5)
    #expect(bar.addressMaxWidth == 343)
    #expect(DuoMetrics.toolbarLayout(width: 200).addressMaxWidth == 0)
  }

  @Test func `the command bar spans the Duo cover below its status strip`() {
    let insets = EdgeInsets(top: 0, leading: 0, bottom: 34, trailing: 84)
    let cover = ScreenSpace(size: CGSize(width: 382, height: 644), safeInsets: insets, hinge: .closed)
    #expect(DuoMetrics.commandBarIgnoredEdges(in: cover) == [.top, .trailing])
    let bar = DuoMetrics.commandBarPlacement(availableWidth: cover.screen.width, safeTop: insets.top, keyboardTop: 374)
    #expect(bar == .init(top: 160, left: 16, width: 434, maxHeight: 190))
  }

  @Test func `the command bar starts 127 under the card top and stops 24 over the keyboard or at 484`() {
    let (screen, insets) = Self.portrait
    let upright = DuoMetrics.commandBarPlacement(availableWidth: screen.width, safeTop: insets.top, keyboardTop: DuoMetrics.commandBarKeyboardTop(height: screen.height, lift: 336))
    #expect(upright == .init(top: 190, left: 16, width: 637, maxHeight: 401))
    let tall = DuoMetrics.commandBarPlacement(availableWidth: screen.width, safeTop: insets.top, keyboardTop: DuoMetrics.commandBarKeyboardTop(height: screen.height, lift: 34))
    #expect(tall.maxHeight == 484)
    #expect(DuoMetrics.commandBarIgnoredEdges(in: ScreenSpace(safeInsets: Self.landscape.insets)) == .top)
    let safeWidth = Self.landscape.screen.width - Self.landscape.insets.leading - Self.landscape.insets.trailing
    let side = DuoMetrics.commandBarPlacement(availableWidth: safeWidth, safeTop: Self.landscape.insets.top, keyboardTop: DuoMetrics.commandBarKeyboardTop(height: Self.landscape.screen.height, lift: 21))
    #expect(side == .init(top: 160, left: 16, width: 801, maxHeight: 464))
    #expect(DuoMetrics.commandBarPlacement(availableWidth: safeWidth, safeTop: Self.landscape.insets.top, keyboardTop: 100).maxHeight == 0)
  }

  @Test func `with the keyboard up, the command bar stays at the same screen spot inside the lifted search stage`() {
    let (screen, insets) = Self.portrait
    let lift: CGFloat = 336
    let stage = screen.height - insets.bottom
    let stageTop = DuoMetrics.commandBarKeyboardTop(height: screen.height, lift: lift) - stage
    #expect(stageTop == -302)
    let riding = DuoMetrics.commandBarPlacement(availableWidth: screen.width, safeTop: insets.top, keyboardTop: stage, stageTop: stageTop)
    #expect(riding == .init(top: 492, left: 16, width: 637, maxHeight: 401))
    #expect(riding.top + stageTop == 190)
    let resting = DuoMetrics.commandBarPlacement(availableWidth: screen.width, safeTop: insets.top, keyboardTop: stage, stageTop: 0)
    #expect(resting.top == 190)
  }

  @Test func `the command bar fades in from 0.96 scale and under Reduce Motion only fades`() {
    #expect(DuoMetrics.commandBarRise(0, reduceMotion: false) == .init(opacity: 0, scale: 0.96))
    #expect(DuoMetrics.commandBarRise(1, reduceMotion: false) == .init(opacity: 1, scale: 1))
    #expect(DuoMetrics.commandBarRise(0, reduceMotion: true) == .init(opacity: 0, scale: 1))
    #expect(DuoMetrics.commandBarRise(3, reduceMotion: false) == .init(opacity: 1, scale: 1))
  }

  @Test func `half open, the card stops 11 over the fold, at least 120 high, and the panel fills below it`() {
    let fold = ScreenLayout.Fold(top: 465.5, bottom: 485.5)
    let (screen, insets) = Self.portrait
    #expect(DuoMetrics.splitCardFrame(width: 669, insets: insets, fold: fold) == CGRect(x: 11, y: 63, width: 647, height: 391.5))
    #expect(DuoMetrics.splitCardFrame(width: 669, insets: insets, fold: .init(top: 100, bottom: 120)).height == 120)
    #expect(DuoMetrics.splitPanelFrame(screen: screen, fold: fold) == CGRect(x: 0, y: 485.5, width: 669, height: 465.5))
    #expect(DuoMetrics.splitPanelFrame(screen: screen, fold: .init(top: 990, bottom: 1000)).height == 0)
  }

  @Test func `half open with side insets, the card keeps the toolbar clear of the status bar icons on both sides`() {
    let fold = ScreenLayout.Fold(top: 465.5, bottom: 485.5)
    let lopsided = EdgeInsets(top: 59, leading: 0, bottom: 34, trailing: 84)
    let card = DuoMetrics.splitCardFrame(width: 669, insets: lopsided, fold: fold)
    #expect(card == CGRect(x: 11, y: 63, width: 563, height: 391.5))
    #expect(card.maxX == 669 - lopsided.trailing - DuoMetrics.cardInset)
    #expect(DuoMetrics.toolbarFrame(card: card).maxX == card.maxX)
    let even = EdgeInsets(top: 0, leading: 59, bottom: 21, trailing: 59)
    #expect(DuoMetrics.splitCardFrame(width: 951, insets: even, fold: fold) == CGRect(x: 70, y: 33, width: 811, height: 421.5))
    #expect(DuoMetrics.splitCardFrame(width: 100, insets: even, fold: fold).width == 0)
  }

  @Test func `with Page Border on, an 11 inch iPad Pro on its side gets today's card`() {
    let (screen, insets) = Self.iPadPro11
    let card = DuoMetrics.wideCardFrame(screen: screen, insets: insets, bordered: true)
    #expect(card == DuoMetrics.wideCardFrame(screen: screen, insets: insets))
    #expect(card == CGRect(x: 11, y: 33, width: 1188, height: 792))
    #expect(DuoMetrics.toolbarFrame(card: card) == CGRect(x: 11, y: 42, width: 1188, height: 45))
    #expect(DuoMetrics.sidebarFrame(screen: screen, insets: insets) == CGRect(x: 11, y: 11, width: 260, height: 814))
  }

  @Test func `with Page Border off, the card fills the safe width from the status bar to the bottom edge`() {
    let ipad = Self.iPadPro11
    let card = DuoMetrics.wideCardFrame(screen: ipad.screen, insets: ipad.insets, bordered: false)
    #expect(card == CGRect(x: 0, y: 24, width: 1210, height: 810))
    #expect(DuoMetrics.toolbarFrame(card: card) == CGRect(x: 0, y: 33, width: 1210, height: 45))
    #expect(DuoMetrics.wideCardFrame(screen: Self.landscape.screen, insets: Self.landscape.insets, bordered: false) == CGRect(x: 59, y: 0, width: 833, height: 669))
    #expect(DuoMetrics.wideCardFrame(screen: Self.portrait.screen, insets: Self.portrait.insets, bordered: false) == CGRect(x: 0, y: 59, width: 669, height: 892))
  }

  @Test func `the card's corner is the chosen radius with the border on, held to 0 to 24 in whole points, and square with it off`() {
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: 16) == .init(bordered: true, radius: DuoMetrics.cardRadius))
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: 0) == .init(bordered: true, radius: 0))
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: 24) == .init(bordered: true, radius: 24))
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: 40).radius == 24)
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: -3).radius == 0)
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: 7.6).radius == 8)
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: .nan).radius == 16)
    #expect(DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: .infinity).radius == 16)
    #expect(DuoMetrics.wideCardEdge(pageBorder: false, cornerRadius: 20) == .init(bordered: false, radius: 0))
    #expect(DuoMetrics.splitCardEdge == .init(bordered: true, radius: 16))
  }

  @Test func `bar side insets follow each side's own safe area`() {
    let insets = BarInsets(displayCorner: nil)
    #expect(insets.sideInsets(safeLeading: 0, safeTrailing: 84) == (16, 100))
    #expect(insets.sideInsets(safeLeading: 62, safeTrailing: 62) == (78, 78))
    #expect(insets.sideInsets(safeLeading: 0, safeTrailing: 0) == (insets.sideInset(safeSide: 0), insets.sideInset(safeSide: 0)))
  }
}
