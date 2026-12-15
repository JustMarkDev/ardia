import Testing
@testable import ArdiaShell

@Suite struct SpaceScopeTests {
  static func tab(_ id: String, space: String? = nil, isPrivate: Bool = false) -> CoreTab {
    CoreTab(id: id, url: "https://\(id).example", title: id, isPrivate: isPrivate, spaceId: space, lastActiveMs: 1)
  }

  static let work = SpaceScope(current: "work", defaultId: "home", known: ["home", "work"])

  @Test func `without Spaces every tab is in scope`() {
    #expect(!SpaceScope.unsplit.isSplit)
    #expect(SpaceScope.unsplit.contains(Self.tab("a", space: "work")))
    #expect(!SpaceScope(current: "gone", defaultId: "home", known: ["home"]).isSplit)
  }

  @Test func `a tab belongs to its own Space, and unknown or missing Spaces fall back to the default, like Expo's spaceOf`() {
    #expect(Self.work.contains(Self.tab("a", space: "work")))
    #expect(!Self.work.contains(Self.tab("b", space: "home")))
    #expect(!Self.work.contains(Self.tab("c")))
    #expect(!Self.work.contains(Self.tab("d", space: "deleted")))
    let home = SpaceScope(current: "home", defaultId: "home", known: ["home", "work"])
    #expect(home.contains(Self.tab("c")))
    #expect(home.contains(Self.tab("d", space: "deleted")))
  }

  @Test func `private tabs are never filtered by Space`() {
    #expect(Self.work.contains(Self.tab("p", space: "home", isPrivate: true)))
  }

  @Test func `a Space the deck assigned wins over the stored one`() {
    let scope = SpaceScope(current: "work", defaultId: "home", known: ["home", "work"], assigned: ["b": "work"])
    #expect(scope.contains(Self.tab("b", space: "home")))
  }

  @Test func `the mini player docks with the bar only while browsing`() {
    let folded = MiniPlayerDock(fold: 1, hidden: false, dark: true)
    #expect(MiniPlayerDock.on(.browsing, browsing: folded) == folded)
    #expect(MiniPlayerDock.on(.deck, browsing: folded) == .resting)
    #expect(MiniPlayerDock.on(.start, browsing: MiniPlayerDock(fold: 0, hidden: true, dark: nil)) == .resting)
  }
}
