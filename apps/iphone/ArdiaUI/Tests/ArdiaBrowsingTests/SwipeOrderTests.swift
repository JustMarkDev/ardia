import ArdiaShell
import Testing
@testable import ArdiaBrowsing

@Suite struct SwipeOrderTests {
  static func tab(_ id: String, _ lastActive: Int64) -> CoreTab {
    CoreTab(id: id, url: "https://\(id).example", title: id, isPrivate: false, lastActiveMs: lastActive)
  }

  @Test func `the bar swipes in the deck's order: least recent first, the selected tab last`() {
    let tabs = [Self.tab("alpha", 30), Self.tab("gamma", 10), Self.tab("beta", 20)]
    #expect(SwipeOrder.recency(tabs, selectedId: "alpha").map(\.id) == ["gamma", "beta", "alpha"])
    #expect(SwipeOrder.recency(tabs, selectedId: "gamma").map(\.id) == ["beta", "alpha", "gamma"])
  }

  @Test func `tabs used at the same moment keep their position`() {
    let tabs = [Self.tab("a", 5), Self.tab("b", 5), Self.tab("c", 5)]
    #expect(SwipeOrder.recency(tabs, selectedId: nil).map(\.id) == ["a", "b", "c"])
  }

  @Test func `a run of swipes keeps the line it started with, drops closed tabs and adds new ones at the end`() {
    let live = [Self.tab("b", 1), Self.tab("c", 2), Self.tab("a", 3)]
    #expect(SwipeOrder.line(live, frozen: nil).map(\.id) == ["b", "c", "a"])
    #expect(SwipeOrder.line(live, frozen: ["a", "gone", "b", "c"]).map(\.id) == ["a", "b", "c"])
    #expect(SwipeOrder.line(live + [Self.tab("d", 4)], frozen: ["a", "b", "c"]).map(\.id) == ["a", "b", "c", "d"])
  }
}
