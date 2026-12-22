import ArdiaDesign
import SwiftUI
import Testing
@testable import ArdiaBrowsing

@Suite struct HeldInsetsTests {
  static let safe = EdgeInsets(top: 62, leading: 0, bottom: 34, trailing: 0)

  static func held(_ pager: BarPager, deck: DeckTransitionPhase? = .idle) -> EdgeInsets? {
    HeldInsets.whileMoving(deck: deck, pager: pager, safe: safe)
  }

  static func pager() -> BarPager {
    let pager = BarPager(now: { 0 })
    pager.configure(stride: 414, before: 1, after: 1)
    return pager
  }

  @Test func `a page keeps its insets from the first touch of a bar swipe until it has settled`() {
    let pager = Self.pager()
    #expect(Self.held(pager) == nil)
    pager.begin()
    #expect(Self.held(pager) == Self.safe)
    pager.drag(-300)
    #expect(Self.held(pager) == Self.safe)
    #expect(pager.end(velocity: 0) == 1)
    #expect(Self.held(pager) == Self.safe)
    pager.hold()
    #expect(Self.held(pager) == Self.safe)
    pager.reset()
    #expect(Self.held(pager) == nil)
  }

  @Test func `a touch that never moves the page lets go of its insets`() {
    let pager = Self.pager()
    pager.begin()
    #expect(pager.end(velocity: 0) == 0)
    #expect(Self.held(pager) == nil)
  }

  @Test func `a page keeps its insets in every phase of moving to or from Tabs`() {
    let pager = Self.pager()
    for phase in [DeckTransitionPhase.pulling(tabID: "a"), .landingInDeck(tabID: "a"), .returningToPage(tabID: "a"), .openingCard(tabID: "a")] {
      #expect(Self.held(pager, deck: phase) == Self.safe)
    }
    #expect(Self.held(pager, deck: nil) == nil)
  }
}
