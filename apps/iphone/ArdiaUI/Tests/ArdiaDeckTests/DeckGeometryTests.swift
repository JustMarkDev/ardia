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

  @Test(arguments: [(CGFloat(0), CGFloat(1)), (-1, 0.98), (-2, 0.91), (-10, 0.6)])
  func `pile scale shrinks and floors at 0.6`(relative: CGFloat, scale: CGFloat) {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(Self.close(g.pileScale(relative), scale, within: 0.0001))
  }

  @Test func `rubber band resists past both ends`() {
    #expect(DeckGeometry.rubberBand(2, count: 5) == 2)
    #expect(DeckGeometry.rubberBand(-1, count: 5) == -0.35)
    #expect(DeckGeometry.rubberBand(5, count: 5) == 4.35)
  }

  @Test func `a flick travels at most eight cards and lands inside the deck`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    #expect(g.settleTarget(scroll: 30, velocity: 100_000, count: 60) == 22)
    #expect(g.settleTarget(scroll: 30, velocity: -100_000, count: 60) == 38)
    #expect(g.settleTarget(scroll: 1, velocity: 100_000, count: 60) == 0)
    #expect(g.settleTarget(scroll: 2.4, velocity: 0, count: 60) == 2)
    #expect(g.settleTarget(scroll: 2.5, velocity: 0, count: 60) == 3)
    #expect(g.settleTarget(scroll: 0, velocity: 0, count: 0) == 0)
  }

  @Test(arguments: [
    (CGFloat(-10), CGFloat(-600), true),
    (-200, 0, true),
    (-200, 300, false),
    (-100, 0, false),
    (20, -900, false),
  ])
  func `lift closes on a fast flick or past a third of the card`(translation: CGFloat, velocity: CGFloat, closes: Bool) {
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

  @Test func `opening from a page centers that page's card, even the last one, like Expo`() {
    #expect(DeckGeometry.openingScroll(index: 2, count: 3) == 2)
    #expect(DeckGeometry.openingScroll(index: 0, count: 3) == 0)
    #expect(DeckGeometry.openingScroll(index: 0, count: 1) == 0)
    #expect(DeckGeometry.openingScroll(index: 5, count: 3) == 2)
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
