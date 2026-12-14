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

  @Test func `bar swipes stay in the current Space, like Expo's spaceTabs, and keep the tab on screen`() {
    let tabs = [
      CoreTab(id: "home1", url: "https://h1.example", title: "h1", isPrivate: false, spaceId: "home", lastActiveMs: 1),
      CoreTab(id: "work1", url: "https://w1.example", title: "w1", isPrivate: false, spaceId: "work", lastActiveMs: 2),
      CoreTab(id: "home2", url: "https://h2.example", title: "h2", isPrivate: false, lastActiveMs: 3),
      CoreTab(id: "work2", url: "https://w2.example", title: "w2", isPrivate: false, spaceId: "work", lastActiveMs: 4),
    ]
    let work = SpaceScope(current: "work", defaultId: "home", known: ["home", "work"])
    #expect(SwipeOrder.scoped(tabs, to: work, keeping: "work2").map(\.id) == ["work1", "work2"])
    let home = SpaceScope(current: "home", defaultId: "home", known: ["home", "work"])
    #expect(SwipeOrder.scoped(tabs, to: home, keeping: "home1").map(\.id) == ["home1", "home2"])
    #expect(SwipeOrder.scoped(tabs, to: home, keeping: "work2").map(\.id) == ["home1", "home2", "work2"])
    #expect(SwipeOrder.scoped(tabs, to: .unsplit, keeping: nil).map(\.id) == tabs.map(\.id))
  }

  @Test func `the bar's recent tabs menu keeps to the current Space and lists eight at most`() {
    let work = SpaceScope(current: "work", defaultId: "home", known: ["home", "work"])
    let tabs: [CoreTab] = (0..<12).map { (index: Int) -> CoreTab in
      let id = "t\(index)"
      let space = index % 3 == 0 ? "home" : "work"
      return CoreTab(id: id, url: "https://\(id).example", title: id, isPrivate: index == 11, spaceId: space, lastActiveMs: Int64(100 - index))
    }
    let recent = SwipeOrder.recent(tabs, excluding: "t1", scope: work).map(\.id)
    #expect(recent == ["t2", "t4", "t5", "t7", "t8", "t10", "t11"])
    #expect(SwipeOrder.recent(tabs, excluding: "t1", scope: .unsplit).count == 8)
  }
}
