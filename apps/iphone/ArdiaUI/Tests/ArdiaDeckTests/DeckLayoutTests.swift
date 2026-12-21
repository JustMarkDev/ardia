import ArdiaDesign
import CoreGraphics
import SwiftUI
import Testing
@testable import ArdiaDeck

struct DeckLayoutTests {
  @Test func `the grid counts a half filled last row as a row, so closing its only tile loses one`() {
    let grid = DeckGridLayout(geometry: DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62))
    #expect(grid.rows(count: 0) == 0)
    #expect(grid.rows(count: 1) == 1)
    #expect(grid.rows(count: 12) == 6)
    #expect(grid.rows(count: 11) == 6)
    #expect(grid.rows(count: 11) - grid.rows(count: 10) == 1)
  }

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

  @Test func `a sliding grid page builds only the tiles on screen, where the scrolled grid had them`() {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let grid = DeckGridLayout(geometry: geometry)
    let row = grid.cellHeight + DeckGridLayout.rowSpacing
    let top = grid.visibleSlots(count: 500, contentTop: grid.top, height: geometry.height, width: geometry.width)
    #expect(top.first?.index == 0)
    #expect(top.first?.center.x == DeckGridLayout.edge + grid.columnWidth / 2)
    #expect(top.first?.center.y == grid.top + DeckGridLayout.topPadding + grid.cellHeight / 2)
    let scrolled = grid.visibleSlots(count: 500, contentTop: grid.top - row * 100, height: geometry.height, width: geometry.width)
    let landed = scrolled.first { $0.index == 200 }
    #expect(landed?.center.y == top.first?.center.y)
    #expect((scrolled.first?.index ?? 0) >= 190)
    #expect(scrolled.count <= top.count + grid.columns)
    #expect(scrolled.allSatisfy { $0.center.y + grid.cellHeight / 2 > 0 && $0.center.y - grid.cellHeight / 2 < geometry.height })
    #expect(grid.visibleSlots(count: 0, contentTop: grid.top, height: geometry.height, width: geometry.width).isEmpty)
  }

  @Test func `grid tile face frames match the column layout and resting scroll centres deep rows`() {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let grid = DeckGridLayout(geometry: geometry)
    let twoTabsTop = grid.restingContentTop(for: 0, count: 2, height: geometry.height)
    #expect(twoTabsTop == grid.top)
    let first = grid.faceFrame(at: 0, contentTop: twoTabsTop, width: geometry.width)
    let second = grid.faceFrame(at: 1, contentTop: twoTabsTop, width: geometry.width)
    #expect(abs(first.minX - DeckGridLayout.edge) < 0.001)
    #expect(abs(second.minX - (DeckGridLayout.edge + grid.columnWidth + DeckGridLayout.columnSpacing)) < 0.001)
    #expect(abs(first.minY - (grid.top + DeckGridLayout.topPadding + DeckGridLayout.headerRow + DeckGridLayout.belowHeader)) < 0.001)
    #expect(first.minY == second.minY)
    #expect(first.size == CGSize(width: grid.columnWidth, height: grid.faceHeight))

    let middleTop = grid.restingContentTop(for: 10, count: 20, height: geometry.height)
    let middleFace = grid.faceFrame(at: 10, contentTop: middleTop, width: geometry.width)
    let viewportCenter = grid.top + (geometry.height - grid.top - grid.bottom) / 2
    let middleCellCenter = middleFace.minY - DeckGridLayout.headerRow - DeckGridLayout.belowHeader + grid.cellHeight / 2
    #expect(abs(middleCellCenter - viewportCenter) < 0.001)

    let lastTop = grid.restingContentTop(for: 19, count: 20, height: geometry.height)
    let lastFace = grid.faceFrame(at: 19, contentTop: lastTop, width: geometry.width)
    #expect(abs(lastFace.maxY - (geometry.height - grid.bottom)) < 0.001)
  }

  @Test(arguments: [
    (CGFloat(10), CGFloat(600), true),
    (100, -300, false),
    (90, 0, true),
    (-90, 0, true),
    (40, 0, false),
    (70, 0, true),
    (55, 150, true),
    (55, 0, false),
  ])
  func `grid swipe closes on velocity or when its momentum carries past two fifths of the tile`(dx: CGFloat, velocity: CGFloat, closes: Bool) {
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
    (CGFloat(96), CGFloat(0), true),
    (95, 0, false),
    (32, -1400, true),
    (30, -3000, false),
    (44, -100, false),
    (392, -1400, true),
    (300, 250, false),
    (200, 120, true),
    (60, -240, true),
    (60, -200, false),
    (80, -200, true),
  ])
  func `the pull lands where its momentum would carry it past 96 points, never on a twitch, and a downward fling vetoes it`(travel: CGFloat, velocityY: CGFloat, lands: Bool) {
    #expect(DeckPullDecision.lands(travel: travel, velocityY: velocityY) == lands)
  }

  @Test(arguments: [
    (CGFloat(50), CGFloat(0), true, true),
    (50, 119, true, true),
    (50, 120, true, false),
    (50, 0, false, false),
    (120, 0, false, true),
  ])
  func `an armed pull lands unless the finger is heading back down`(travel: CGFloat, velocityY: CGFloat, armed: Bool, lands: Bool) {
    #expect(DeckPullDecision.releaseLands(travel: travel, velocityY: velocityY, armed: armed) == lands)
  }

  @Test func `pull travel follows the finger from the first point with no dead zone`() {
    #expect(DeckPullDecision.travel(finger: -4) == 0)
    #expect(DeckPullDecision.travel(finger: 1) == 1)
    #expect(DeckPullDecision.travel(finger: 120) == 120)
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
    let early = (1...6).map { DeckPull.staggered(0.5, distance: $0) }
    #expect(early[0] < 0.5 && early[0] > 0.45)
    #expect(zip(early, early.dropFirst(3)).allSatisfy { $0 > $1 + 0.1 })
    #expect(early[3] == early[5])
    #expect((1...8).allSatisfy { DeckPull.staggered(1, distance: $0) == 1 && DeckPull.staggered(0, distance: $0) == 0 })
  }

  @Test(arguments: [CGFloat(0), -1.4, 1, 2.3])
  func `a card's title and close button stay on the card while the page slides, the card lifts or it fans out of the pull`(relative: CGFloat) {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let resting = g.header(relative, isLast: false)
    for slide in [CGFloat(0), -180, 402] {
      for lift in [CGFloat(0), -90] {
        for reveal in [nil, CGFloat(0), 0.35, 1] {
          let tuck = reveal.map { DeckCardTuck(behind: relative - 1, reveal: $0) }
          let pose = g.cardPose(relative, isLast: false, lift: lift, slide: slide, tuck: tuck)
          #expect(abs(pose.header.left - DeckHeaderLayout.inset - pose.frame.minX) < 0.001)
          #expect(abs(pose.header.available - resting.available) < 0.001)
          #expect(abs(pose.frame.width - g.cardWidth * pose.scale) < 0.001)
        }
      }
    }
    let settled = g.cardPose(relative, isLast: false, tuck: DeckCardTuck(behind: relative - 1, reveal: 1))
    let idle = g.cardPose(relative, isLast: false)
    #expect(idle.frame == g.cardFrame(relative) && abs(idle.header.left - resting.left) < 0.001 && abs(idle.header.available - resting.available) < 0.001)
    #expect(abs(settled.frame.minX - idle.frame.minX) < 0.001 && abs(settled.frame.minY - idle.frame.minY) < 0.001)
    #expect(abs(settled.frame.width - idle.frame.width) < 0.001 && abs(settled.header.left - idle.header.left) < 0.001)
  }

  @Test func `a pressed card takes its title and close button in with it, keeping the same gap in proportion`() {
    let g = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    for relative in [CGFloat(0), -1, 1] {
      let rest = g.cardPose(relative, isLast: false)
      let held = g.cardPose(relative, isLast: false, press: 0.97)
      #expect(abs(held.frame.midX - rest.frame.midX) < 0.001 && abs(held.frame.midY - rest.frame.midY) < 0.001)
      #expect(abs(held.frame.width - rest.frame.width * 0.97) < 0.001 && abs(held.scale - rest.scale * 0.97) < 0.001)
      #expect(abs((held.header.left - held.frame.minX) - (rest.header.left - rest.frame.minX) * 0.97) < 0.001)
      #expect(abs((held.frame.minY - held.headerBottom) - (rest.frame.minY - rest.headerBottom) * 0.97) < 0.001)
      #expect(held.header.available == rest.header.available && held.headerScale == 0.97)
    }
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

  @Test func `a pulled card's title arrives with the card, fully shown before the landing spring's tail`() {
    #expect(DeckHeaderLayout.arrival(pull: 0) == 0)
    #expect(DeckHeaderLayout.arrival(pull: 0.6) == 0)
    #expect(DeckHeaderLayout.arrival(pull: 0.96) == 1)
    #expect(DeckHeaderLayout.arrival(pull: 1) == 1)
    let steps = stride(from: 0.0, through: 1.0, by: 0.05).map { DeckHeaderLayout.arrival(pull: CGFloat($0)) }
    #expect(zip(steps, steps.dropFirst()).allSatisfy { $0 <= $1 })
  }

  @Test func `an opening card's title fades over a tenth of a second and is gone well before the page fills the screen`() {
    let curve = SpringValue(from: 1, target: 0, velocity: -DeckPull.openLaunch, token: DeckPull.open)
    let fades = (1...120).map { DeckHeaderLayout.departure(open: CGFloat(curve.value(at: Double($0) / 120))) }
    #expect(zip(fades, fades.dropFirst()).allSatisfy { $0 >= $1 })
    #expect(fades.filter { $0 > 0 && $0 < 1 }.count >= 12)
    #expect(DeckHeaderLayout.departure(open: 0.3) == 0)
  }

  @Test func `opening a card closes the last pixels quickly without a visible overshoot`() {
    let gap = 874.0
    let curve = SpringValue(from: 1, target: 0, velocity: -DeckPull.openLaunch, token: DeckPull.open)
    let positions = (1...240).map { curve.value(at: Double($0) / 240) * gap }
    #expect(positions.allSatisfy { $0 > -0.5 })
    #expect(abs(curve.value(at: 0.45)) * gap < 1)
  }

  @Test func `a card's visible slice ends where the next card covers it and keeps its pressed corners`() {
    let bounds = CGRect(x: 0, y: 0, width: 300, height: 600)
    let pressed = DeckCardOutline(size: bounds.size, scale: 0.9, corner: 40, visibleWidth: 200)
    #expect(pressed.visible(in: bounds) == CGRect(x: 15, y: 30, width: 200, height: 540))
    #expect(pressed.radius(width: 200) == 36)
    #expect(DeckCardOutline(size: bounds.size, corner: 40).visible(in: bounds) == bounds)
    #expect(DeckCardOutline(size: bounds.size, corner: 40, visibleWidth: 900).visible(in: bounds) == bounds)
    #expect(DeckCardOutline(size: bounds.size, corner: 40, visibleWidth: 30).radius(width: 30) == 15)
  }
}
