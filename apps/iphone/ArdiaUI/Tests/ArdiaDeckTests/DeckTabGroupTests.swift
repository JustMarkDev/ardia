import ArdiaDesign
import ArdiaShell
import Foundation
import Testing
@testable import ArdiaDeck

struct DeckTabGroupTests {
  static let tabs = [
    CoreTab(id: "a", url: "https://github.com/a", title: "A", isPrivate: false, lastActiveMs: 1),
    CoreTab(id: "b", url: "https://news.example/b", title: "B", isPrivate: false, lastActiveMs: 2),
    CoreTab(id: "c", url: "https://gist.github.com/c", title: "C", isPrivate: false, lastActiveMs: 3),
    CoreTab(id: "d", url: "https://solo.example.org/", title: "D", isPrivate: false, lastActiveMs: 4),
    CoreTab(id: "e", url: "https://news.example/e", title: "E", isPrivate: false, lastActiveMs: 5),
    CoreTab(id: "p", url: "https://github.com/p", title: "P", isPrivate: true, lastActiveMs: 6),
  ]

  static func fixture(selected: String? = "d") -> (AppModel, ShellDeckSource, DeckModel) {
    DeckTabCleanupTests.fixture(Self.tabs, selected: selected)
  }

  @Test func `groups gather their members at the first member's place in tab order`() {
    let group = TabGroupEntry(id: "g", name: "G", tabIDs: ["d", "b"])
    let slots = TabGroupLayout.arranged(["a", "b", "c", "d"], groups: [group])
    #expect(slots.map(\.tabID) == ["a", "b", "d", "c"])
    #expect(slots.map(\.startsGroup) == [false, true, false, false])
    #expect(TabGroupLayout.scoped([group], to: ["a", "c"]).isEmpty)
  }

  @Test func `in a stack, a group sits at its most recent member so the current tab stays on top`() {
    let group = TabGroupEntry(id: "g", name: "G", tabIDs: ["d", "b"])
    let slots = TabGroupLayout.arranged(["a", "b", "c", "d"], groups: [group], atLastMember: true)
    #expect(slots.map(\.tabID) == ["a", "c", "b", "d"])
    #expect(slots.map(\.startsGroup) == [false, false, true, false])
  }

  @Test func `a rejected group submission reports the failure`() throws {
    let (app, _, deck) = Self.fixture()
    let editor = DeckGroupEditor.create(tabIDs: ["closed"], suggested: "News")
    deck.groupEditor = editor
    deck.commitGroupEditor(editor, name: "Reading")
    #expect(deck.groups.isEmpty)
    let toast = try #require(app.toasts.current)
    #expect(toast.title == TabGroupCopy.createFailed)
    #expect(toast.outcome == .error)
  }

  @Test func `creating, renaming and changing membership never closes a tab`() throws {
    let (app, source, deck) = Self.fixture()
    deck.createTabGroup(name: "  ", tabIDs: ["a", "c"])
    let group = try #require(deck.groups.first)
    #expect(group.name == "Github")
    #expect(group.tabIDs == ["a", "c"])
    #expect(deck.tabs.first { $0.id == "c" }?.groupName == "Github")
    deck.renameTabGroup(id: group.id, name: "Code")
    deck.addTabs(["d"], toGroup: group.id)
    deck.removeTabsFromGroups(["a"])
    #expect(deck.groups.first?.name == "Code")
    #expect(deck.groups.first?.tabIDs == ["c", "d"])
    deck.ungroupTabGroup(id: group.id)
    #expect(deck.groups.isEmpty)
    #expect(source.snapshot.groups.isEmpty)
    #expect(app.tabs.tabs.count == Self.tabs.count)
    #expect(deck.tabs.count == 5)
  }

  @Test func `collapsing hides members from the deck and opening one expands its group`() throws {
    let (_, _, deck) = Self.fixture()
    deck.createTabGroup(name: "News", tabIDs: ["b", "e"])
    let group = try #require(deck.groups.first)
    deck.toggleCollapsed(group)
    #expect(deck.tabs.map(\.id) == ["a", "c", "d"])
    #expect(deck.groups.first?.isCollapsed == true)
    deck.setQuery("news")
    #expect(deck.tabs.map(\.id) == ["b", "e"])
    deck.setQuery("")
    deck.enter(focusing: "e")
    #expect(deck.groups.first?.isCollapsed == false)
    #expect(deck.tabs.contains { $0.id == "e" })
  }

  @Test func `tidy groups related loose tabs by site, leaves manual groups alone and can be undone`() throws {
    let (app, _, deck) = Self.fixture()
    deck.createTabGroup(name: "Mine", tabIDs: ["a"])
    deck.tidy()
    let names = deck.groups.map(\.name)
    #expect(names.contains("Mine"))
    #expect(names.contains("News"))
    #expect(deck.groups.first { $0.name == "Mine" }?.tabIDs == ["a"])
    #expect(deck.groups.first { $0.name == "News" }?.tabIDs == ["b", "e"])
    #expect(!deck.groups.contains { $0.tabIDs.contains("c") })
    #expect(app.tabs.tabs.count == Self.tabs.count)
    let toast = try #require(app.toasts.current)
    #expect(toast.title == TabGroupCopy.grouped(2))
    try #require(toast.action).perform()
    #expect(deck.groups.map(\.name) == ["Mine"])
  }

  @Test func `undoing tidy keeps a tab the user moved to another group since`() throws {
    let (app, _, deck) = Self.fixture()
    deck.createTabGroup(name: "Mine", tabIDs: ["a"])
    deck.tidyTabs(["b", "d", "e"])
    let mine = try #require(deck.groups.first { $0.name == "Mine" })
    let toast = try #require(app.toasts.current)
    deck.addTabs(["b"], toGroup: mine.id)
    try #require(toast.action).perform()
    #expect(deck.groups.map(\.name) == ["Mine"])
    #expect(deck.groups.first?.tabIDs == ["a", "b"])
  }

  @Test func `tidy keys sites by full hostname and keeps www with the bare host`() throws {
    let tabs = [
      CoreTab(id: "a", url: "https://example.com/a", title: "A", isPrivate: false, lastActiveMs: 1),
      CoreTab(id: "b", url: "https://example.org/b", title: "B", isPrivate: false, lastActiveMs: 2),
      CoreTab(id: "c", url: "https://www.example.com/c", title: "C", isPrivate: false, lastActiveMs: 3),
    ]
    let (_, _, deck) = DeckTabCleanupTests.fixture(tabs, selected: "a")
    deck.tidyTabs(["a", "b", "c"])
    let group = try #require(deck.groups.first)
    #expect(deck.groups.count == 1)
    #expect(group.tabIDs == ["a", "c"])
    #expect(group.name == "Example")
  }

  @Test func `tidy with nothing related says so and changes nothing`() throws {
    let (app, _, deck) = Self.fixture()
    deck.tidyTabs(["a", "d"])
    #expect(deck.groups.isEmpty)
    #expect(try #require(app.toasts.current).title == TabGroupCopy.nothingToTidy)
  }

  @Test func `incognito groups stay on the incognito side`() throws {
    let (_, _, deck) = Self.fixture()
    deck.createTabGroup(name: "Secret", tabIDs: ["p", "a"])
    #expect(deck.groups.isEmpty)
    deck.switchSide(to: .incognito)
    let group = try #require(deck.groups.first)
    #expect(group.isPrivate)
    #expect(group.tabIDs == ["p"])
  }
}
