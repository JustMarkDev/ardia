import ArdiaDesign
import CoreGraphics
import Testing
@testable import ArdiaDeck

struct DeckGeometryTests {
  nonisolated struct Phone: Sendable, CustomTestStringConvertible {
    let width: CGFloat
    let height: CGFloat
    let safeTop: CGFloat
    let cardWidth: CGFloat
    let cardHeight: CGFloat
    var testDescription: String { "\(Int(width)) x \(Int(height))" }
  }

  nonisolated static let phones = [
    Phone(width: 402, height: 874, safeTop: 62, cardWidth: 263.3, cardHeight: 572.5),
    Phone(width: 393, height: 852, safeTop: 59, cardWidth: 257.4, cardHeight: 558.1),
    Phone(width: 440, height: 956, safeTop: 62, cardWidth: 288.2, cardHeight: 626.2),
  ]

  static func close(_ a: CGFloat, _ b: CGFloat, within tolerance: CGFloat = 0.06) -> Bool {
    abs(a - b) <= tolerance
  }

  @Test(arguments: phones)
  func `card size matches the spec`(_ phone: Phone) {
    let g = DeckGeometry(screen: CGSize(width: phone.width, height: phone.height), safeTop: phone.safeTop)
    #expect(Self.close(g.cardWidth, phone.cardWidth))
    #expect(Self.close(g.cardHeight, phone.cardHeight))
  }

  @Test func `the 17 Pro places the focused card at 82 with 222.2 spacing and centre 449.2`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(Self.close(g.focusLeading, 82, within: 0.1))
    #expect(Self.close(g.spacing, 222.2, within: 0.06))
    #expect(Self.close(g.cardCenterY, 449.2, within: 0.06))
    #expect(Self.close(g.barCenterY, 835, within: 0.001))
    #expect(g.cardCorner == 20)
  }

  @Test func `cards to the right step by the spacing and older cards pile to the left`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(Self.close(g.leading(1) - g.leading(0), g.spacing, within: 0.0001))
    let pile = (1...6).map { g.leading(-CGFloat($0)) }
    #expect(zip(pile, pile.dropFirst()).allSatisfy { $0 > $1 })
    #expect(pile.last.map { $0 > -g.cardWidth } == true)
  }

  @Test(arguments: [(CGFloat(0), CGFloat(1), CGFloat(0)), (0.5, 1, 0), (-1, 0.98, 0.07), (-2, 0.91, 0.14), (-10, 0.6, 0.14)])
  func `pile cards shrink to 0.6 and dim up to two cards back`(relative: CGFloat, scale: CGFloat, dim: CGFloat) {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(Self.close(g.pileScale(relative), scale, within: 0.0001))
    #expect(Self.close(g.dim(relative), dim, within: 0.0001))
  }

  @Test func `rubber band follows the scroll view curve past both ends and never reaches a whole card`() {
    #expect(DeckGeometry.rubberBand(2, count: 5) == 2)
    #expect(Self.close(DeckGeometry.rubberBand(-1, count: 5), -0.355, within: 0.001))
    #expect(Self.close(DeckGeometry.rubberBand(5, count: 5), 4.355, within: 0.001))
    #expect(Self.close(DeckGeometry.rubberBand(-0.02, count: 5), -0.011, within: 0.001))
    #expect(DeckGeometry.rubberBand(-50, count: 5) > -1)
  }

  @Test(arguments: [CGFloat(-0.6), -0.2, 1.5, 4.2, 4.9])
  func `undoing the rubber band finds the free scroll and its slope matches the curve`(free: CGFloat) {
    let shown = DeckGeometry.rubberBand(free, count: 5)
    #expect(Self.close(DeckGeometry.unrubberBand(shown, count: 5), free, within: 0.0001))
    let step: CGFloat = 0.0001
    let slope = (DeckGeometry.rubberBand(free + step, count: 5) - DeckGeometry.rubberBand(free - step, count: 5)) / (2 * step)
    #expect(Self.close(DeckGeometry.rubberSlope(shown, count: 5), slope, within: 0.001))
  }

  @Test func `a flick travels at most six cards and lands inside the deck`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(g.settleTarget(scroll: 30, velocity: 100_000, count: 60) == 24)
    #expect(g.settleTarget(scroll: 30, velocity: -100_000, count: 60) == 36)
    #expect(g.settleTarget(scroll: 1, velocity: 100_000, count: 60) == 0)
    #expect(g.settleTarget(scroll: 2.4, velocity: 0, count: 60) == 2)
    #expect(g.settleTarget(scroll: 2.5, velocity: 0, count: 60) == 3)
    #expect(g.settleTarget(scroll: 0, velocity: 0, count: 0) == 0)
  }

  @Test(arguments: [
    (CGFloat(-10), CGFloat(-600), true),
    (-200, 0, true),
    (-120, 0, true),
    (-100, 0, false),
    (-200, 300, false),
    (-300, 140, false),
    (-30, -400, true),
    (-150, -300, true),
    (-60, -300, false),
    (20, -900, false),
  ])
  func `a lifted card goes out unless it is being brought back down`(translation: CGFloat, velocity: CGFloat, closes: Bool) {
    #expect(DeckGeometry.shouldClose(translation: translation, velocity: velocity, cardHeight: 572.5) == closes)
  }

  @Test func `downward lift resists`() {
    #expect(DeckGeometry.lift(-40) == -40)
    #expect(DeckGeometry.lift(100) == 12)
  }

  @Test func `focus starts on the selected tab or two from the end`() {
    #expect(DeckGeometry.initialScroll(count: 0) == 0)
    #expect(DeckGeometry.initialScroll(count: 1) == 0)
    #expect(DeckGeometry.initialScroll(count: 60) == 58)
  }

  @Test(arguments: [
    (2, CGFloat?.none, CGFloat(2)),
    (3, 3.3, 3.3),
    (4, 3.6, 3.6),
    (3, 4, 3),
    (2, 4.5, 2),
    (1, 4.5, 1),
    (0, 0.6, 0),
    (0, 0.4, 0.4),
  ])
  func `leaving a tab always lands with that tab in focus, keeping the old spot only when it already focused it`(index: Int, leftAt: CGFloat?, scroll: CGFloat) {
    #expect(DeckGeometry.returnScroll(index: index, leftAt: leftAt) == scroll)
  }

  @Test func `closing keeps focus on the same tab and clamps trailing removals`() {
    let was = ["a", "b", "c", "d", "e"]
    #expect(DeckGeometry.scrollAfterChange(was: was, next: ["a", "c", "d", "e"], scroll: 3) == 2)
    #expect(DeckGeometry.scrollAfterChange(was: was, next: ["a", "b", "c", "e"], scroll: 3) == 3)
    #expect(DeckGeometry.scrollAfterChange(was: was, next: ["a", "b", "c", "d"], scroll: 4) == 2)
    #expect(DeckGeometry.scrollAfterChange(was: was, next: [], scroll: 4) == 0)
  }

  @Test func `only cards within nine of the focus are mounted`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(g.mountedRange(scroll: 30, count: 60) == 21..<40)
    #expect(g.mountedRange(scroll: 0, count: 3) == 0..<3)
    #expect(g.mountedRange(scroll: 0, count: 0).isEmpty)
  }

  @Test func `a large deck only hits the foremost mounted card`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let count = 1_000
    let scroll = CGFloat(430.25)
    let range = g.mountedRange(scroll: scroll, count: count)
    for x in stride(from: 0, through: 402, by: 8) {
      let point = CGPoint(x: CGFloat(x), y: g.cardCenterY)
      let expected = range.last { g.cardFrame(CGFloat($0) - scroll).contains(point) }
      #expect(g.cardIndex(at: point, count: count, scroll: scroll) == expected)
    }
    let offstage = CGPoint(x: g.cardFrame(12).midX, y: g.cardCenterY)
    #expect(g.cardIndex(at: offstage, count: count, scroll: scroll) == nil)
    #expect(g.cardIndex(at: .zero, count: 0, scroll: 0) == nil)
  }

  @Test func `hit testing finds the top card under a point`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let focus = g.cardFrame(0)
    #expect(g.cardIndex(at: CGPoint(x: focus.midX, y: focus.midY), count: 3, scroll: 1) == 1)
    #expect(g.cardIndex(at: CGPoint(x: 395, y: focus.midY), count: 3, scroll: 1) == 2)
    #expect(g.cardIndex(at: CGPoint(x: focus.midX, y: 20), count: 3, scroll: 1) == nil)
  }

  @Test func `the close plate shows only on wide headers`() {
    #expect(DeckHeaderLayout(cardLeft: 0, visible: 300).closeReveal == 1)
    #expect(DeckHeaderLayout(cardLeft: 0, visible: 124).closeReveal == 0)
    #expect(DeckHeaderLayout(cardLeft: 0, visible: 136).closeReveal == 1)
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let header = g.header(0, isLast: false)
    let y = g.cardFrame(0).minY - DeckGeometry.headerGap - DeckHeaderLayout.height / 2
    #expect(g.closeHit(0, isLast: false, at: CGPoint(x: header.closeCenterX, y: y)))
    #expect(g.closeIndex(at: CGPoint(x: header.closeCenterX, y: y), count: 1_000, scroll: 452) == 452)
    #expect(g.closeIndex(at: CGPoint(x: header.closeCenterX, y: y), count: 0, scroll: 0) == nil)
    #expect(!g.closeHit(-1, isLast: false, at: CGPoint(x: header.closeCenterX, y: y)))
  }
}
