import ArdiaDesign
import CoreGraphics
import Testing
@testable import ArdiaDeck

struct DeckLayoutTests {
  @Test func `the grid fits two 165 point columns on a 402 point phone`() {
    let grid = DeckGridLayout(geometry: DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62))
    #expect(grid.columns == 2)
    #expect(grid.columnWidth == 165)
    #expect(grid.corner == DeckGeometry.Arc.cardCorner)
    #expect(grid.closeCenterInset == 38)
    #expect(grid.top == 118)
    #expect(abs(grid.bottom - 87) < 0.001)
  }

  @Test func `square phones fall back to an 18 point close inset`() {
    let grid = DeckGridLayout(geometry: DeckGeometry(screen: CGSize(width: 375, height: 667), safeTop: 20))
    #expect(grid.corner == DeckGeometry.Arc.cardCorner)
    #expect(grid.closeCenterInset == 18)
  }

  @Test(arguments: [
    (CGFloat(10), CGFloat(600), true),
    (100, -300, false),
    (90, 0, true),
    (-90, 0, true),
    (40, 0, false),
  ])
  func `grid swipe closes on velocity or past half the tile`(dx: CGFloat, velocity: CGFloat, closes: Bool) {
    #expect(DeckGridLayout.swipeCloses(dx: dx, velocity: velocity, width: 165) == closes)
  }

  @Test(arguments: [CGFloat(120), -120, 30, -5])
  func `a released tile departs from under the finger to the fly distance`(dx: CGFloat) {
    let departure = DeckGridLayout.swipeDepartureOffset(dx: dx, width: 165)
    #expect(dx + departure == DeckGridLayout.swipeFlyDistance(dx: dx, width: 165))
    #expect(departure.sign == dx.sign)
    #expect(abs(dx + departure) >= 2 * 165)
  }

  @Test(arguments: [
    (CGFloat(90), CGFloat(0), true),
    (89, 0, false),
    (30, -1400, true),
    (40, -100, false),
    (392, -1400, true),
    (300, 250, false),
    (200, 120, true),
    (60, -500, false),
    (15, -1400, false),
    (16, -900, true),
  ])
  func `the pull lands past 90 points or on a 900 point flick, and a downward fling vetoes it`(travel: CGFloat, velocityY: CGFloat, lands: Bool) {
    #expect(DeckPullDecision.lands(travel: travel, velocityY: velocityY) == lands)
  }

  @Test func `pull travel starts once the finger clears the 22 point activation`() {
    #expect(DeckPullDecision.travel(finger: 10) == 0)
    #expect(DeckPullDecision.travel(finger: 22) == 0)
    #expect(DeckPullDecision.travel(finger: 142) == 120)
  }

  @Test func `the bar glyphs fade from 8 to 44 points of lift and the deck ghosts arrive from 36 to 66`() {
    #expect(DeckPullBar.glyphs(lift: 8) == 1)
    #expect(DeckPullBar.glyphs(lift: 26) == 0.5)
    #expect(DeckPullBar.glyphs(lift: 44) == 0)
    #expect(DeckPullBar.ghosts(lift: 36) == 0)
    #expect(DeckPullBar.ghosts(lift: 51) == 0.5)
    #expect(DeckPullBar.ghosts(lift: 66) == 1)
  }

  @Test func `the deck takes the bar once the lift clears it and gives it back 8 points lower`() {
    #expect(!DeckPullBar.clears(lift: 73, barTop: 70, cleared: false))
    #expect(DeckPullBar.clears(lift: 74, barTop: 70, cleared: false))
    #expect(DeckPullBar.clears(lift: 66, barTop: 70, cleared: true))
    #expect(!DeckPullBar.clears(lift: 65, barTop: 70, cleared: true))
  }

  @Test func `a landing never carries more speed than the spring can stop at the card`() {
    let reach = CGFloat(DeckPull.land.angularFrequency) * 0.5
    #expect(DeckPull.landingVelocity(shrink: 0.5, velocity: 100) == reach)
    #expect(DeckPull.landingVelocity(shrink: 0.5, velocity: 1) == 1)
    #expect(abs(DeckPull.landingVelocity(shrink: 1.2, velocity: -100) + CGFloat(DeckPull.land.angularFrequency) * 0.2) < 0.0001)
  }

  @Test func `other cards tuck behind the pulled card and fan out to their slots as the deck reveals`() {
    let behind = CGRect(x: 100, y: 200, width: 200, height: 400)
    let slot = CGRect(x: 0, y: 220, width: 180, height: 360)
    let tucked = DeckPull.tuck(behind: behind, slot: slot, slotScale: 0.9, reveal: 0)
    #expect(tucked.center == CGPoint(x: behind.midX, y: behind.midY))
    #expect(tucked.scale == DeckPull.tuckScale)
    let out = DeckPull.tuck(behind: behind, slot: slot, slotScale: 0.9, reveal: 1)
    #expect(out.center == CGPoint(x: slot.midX, y: slot.midY))
    #expect(out.scale == 0.9)
  }

  @Test func `the pull rubber bands past the card and a held pose maps back to its travel`() {
    #expect(DeckPull.shrink(travel: 150, pull: 300) == 0.5)
    let past = DeckPull.shrink(travel: 900, pull: 300)
    #expect(past > 1 && past < 1.35)
    #expect(DeckPull.speed(velocityY: -1_000_000, pull: 300) == 14)
    for travel in [CGFloat(0), 120, 300, 480, 900] {
      let shrink = DeckPull.shrink(travel: travel, pull: 300)
      #expect(abs(DeckPull.travel(forShrink: shrink, pull: 300) - travel) < 0.001)
    }
  }

  @Test func `space paging commits one page at half the width`() {
    #expect(SpacePaging.target(dx: -210, velocity: 0, index: 0, count: 3, width: 402) == 1)
    #expect(SpacePaging.target(dx: -100, velocity: -600, index: 0, count: 3, width: 402) == 1)
    #expect(SpacePaging.target(dx: -100, velocity: 0, index: 0, count: 3, width: 402) == 0)
    #expect(SpacePaging.target(dx: -900, velocity: -9000, index: 2, count: 3, width: 402) == 2)
    #expect(SpacePaging.target(dx: 300, velocity: 0, index: 1, count: 3, width: 402) == 0)
  }

  @Test func `space paging rubber bands at the ends`() {
    let end = SpacePaging.offset(dx: 400, index: 0, count: 2, width: 402)
    #expect(end > 0 && end < 402 * 0.18)
    #expect(SpacePaging.offset(dx: -500, index: 0, count: 2, width: 402) == -402)
  }

  @Test func `deck order keeps shown order and slots new tabs before their next neighbour`() {
    #expect(DeckOrder.merge(shown: ["b", "a"], live: ["a", "b", "c"]) == ["b", "a", "c"])
    #expect(DeckOrder.merge(shown: ["a", "c"], live: ["a", "b", "c"]) == ["a", "b", "c"])
    #expect(DeckOrder.merge(shown: ["x", "a"], live: ["a"]) == ["a"])
    #expect(DeckOrder.moving("c", before: "a", in: ["a", "b", "c"]) == ["c", "a", "b"])
    #expect(DeckOrder.moving("a", before: nil, in: ["a", "b", "c"]) == ["b", "c", "a"])
  }

  @Test(arguments: [
    ("a", "c", ["a", "b", "c", "d"], ["b", "c", "a", "d"]),
    ("a", "d", ["a", "b", "c", "d"], ["b", "c", "d", "a"]),
    ("d", "b", ["a", "b", "c", "d"], ["a", "d", "b", "c"]),
    ("c", "b", ["a", "b", "c", "d"], ["a", "c", "b", "d"]),
  ])
  func `dragging over a tile takes its place`(id: String, target: String, order: [String], expected: [String]) throws {
    let move = try #require(DeckOrder.move(id, over: target, in: order))
    #expect(DeckOrder.moving(move.id, before: move.before, in: order) == expected)
  }

  @Test func `restoring puts a dragged tab back before its original neighbour`() throws {
    let original = ["a", "b", "c", "d"]
    let back = try #require(DeckOrder.restore("b", in: ["a", "c", "d", "b"], original: original))
    #expect(DeckOrder.moving(back.id, before: back.before, in: ["a", "c", "d", "b"]) == original)
    let last = try #require(DeckOrder.restore("d", in: ["d", "a", "b", "c"], original: original))
    #expect(DeckOrder.moving(last.id, before: last.before, in: ["d", "a", "b", "c"]) == original)
    #expect(DeckOrder.restore("b", in: original, original: original) == nil)
    #expect(DeckOrder.move("b", over: "b", in: original) == nil)
  }
}
