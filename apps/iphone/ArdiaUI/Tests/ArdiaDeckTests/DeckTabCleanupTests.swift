import ArdiaDesign
import ArdiaShell
import Foundation
import Synchronization
import Testing
@testable import ArdiaDeck

nonisolated final class RefusingCore: CoreServices {
  let base: PreviewCoreServices
  let refusesOpen = Mutex(false)
  let refusedCloses = Mutex<Set<String>>([])

  init(_ base: PreviewCoreServices) {
    self.base = base
  }

  func validateExternalUrl(_ text: String, source: UrlSource) throws(CoreError) -> ValidatedUrl {
    try base.validateExternalUrl(text, source: source)
  }

  func displayUrl(_ url: String) -> DisplayUrl { base.displayUrl(url) }
  var tabsRevision: UInt64 { base.tabsRevision }
  func tabsSnapshot() -> CoreTabsSnapshot { base.tabsSnapshot() }

  func apply(_ action: CoreTabAction, nowMs: Int64) throws(CoreError) -> CoreTabsSnapshot {
    switch action {
    case .open where refusesOpen.withLock({ $0 }):
      throw .storage(code: .busy)
    case .close(let id) where refusedCloses.withLock({ $0.contains(id) }):
      throw .storage(code: .busy)
    default:
      return try base.apply(action, nowMs: nowMs)
    }
  }

  func ingestOutbox() async throws(CoreError) -> UInt32 { try await base.ingestOutbox() }
  func ingestOutboxReport() async throws(CoreError) -> OutboxReport { OutboxReport(applied: try await ingestOutbox()) }
  func runSyncCycle() async {}
  func checkpoint() async throws(CoreError) { try await base.checkpoint() }
  func trimMemory() { base.trimMemory() }
  func close() async { await base.close() }
  func events() -> AsyncStream<CoreEvent> { base.events() }
  var omnibox: (any OmniboxServices)? { nil }
}

struct DeckTabCleanupTests {
  static func counter() -> @Sendable () -> String {
    let counter = Mutex(0)
    return {
      "new" + String(counter.withLock { value in
        value += 1
        return value
      })
    }
  }

  static func fixture(
    _ tabs: [CoreTab], selected: String?, spaces: [DeckSpace] = [], refusing: Bool = false
  ) -> (AppModel, ShellDeckSource, DeckModel) {
    let preview = PreviewCoreServices(tabs: tabs, selectedId: selected, makeID: counter())
    let core: any CoreServices = refusing ? RefusingCore(preview) : preview
    let app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    let source = ShellDeckSource(model: app, spaces: spaces)
    let deck = DeckModel(source: source, app: app)
    deck.enter(focusing: selected)
    return (app, source, deck)
  }

  static let duplicates = [
    CoreTab(id: "a", url: "https://dup.example/", title: "A", isPrivate: false, lastActiveMs: 1),
    CoreTab(id: "b", url: "https://dup.example/#", title: "B", isPrivate: false, lastActiveMs: 2),
    CoreTab(id: "c", url: "https://dup.example", title: "C", isPrivate: false, lastActiveMs: 3),
    CoreTab(id: "d", url: "https://other.example/", title: "D", isPrivate: false, lastActiveMs: 4),
    CoreTab(id: "p", url: "https://dup.example/", title: "P", isPrivate: true, lastActiveMs: 5),
  ]

  static let plain = (1...4).map {
    CoreTab(id: "t\($0)", url: "https://example.com/\($0)", title: "Tab \($0)", isPrivate: false, lastActiveMs: Int64($0))
  } + [CoreTab(id: "p1", url: "https://secret.example/", title: "Secret", isPrivate: true, lastActiveMs: 9)]

  @Test func `same page keys keep the fragment and drop an empty one and a trailing slash`() {
    #expect(DeckDuplicates.samePageKey("https://dup.example/") == "https://dup.example")
    #expect(DeckDuplicates.samePageKey("https://dup.example/#") == "https://dup.example")
    #expect(DeckDuplicates.samePageKey("https://dup.example/#top") == "https://dup.example#top")
    #expect(DeckDuplicates.samePageKey("https://app.example/#/inbox/") == "https://app.example#/inbox")
    #expect(DeckDuplicates.samePageKey("https://dup.example/path/") == "https://dup.example/path")
    #expect(DeckDuplicates.samePageKey("https://app.example/#!/inbox") == "https://app.example#!/inbox")
    #expect(DeckDuplicates.samePageKey("") == "")
  }

  @Test func `page keys drop path slashes and preserve query slashes`() {
    for path in ["https://a.example/x", "https://a.example#/search"] {
      #expect(DeckDuplicates.samePageKey(path + "?q=/") != DeckDuplicates.samePageKey(path + "?q="))
      #expect(DeckDuplicates.samePageKey(path + "/?q=1") == DeckDuplicates.samePageKey(path + "?q=1"))
      #expect(DeckDuplicates.samePageKey(path + "/?q=/") == path + "?q=/")
    }
  }

  @Test func `duplicates keep the selected tab, else the most recent one, and list the rest in tab order`() {
    let candidates = [
      DeckDuplicates.Candidate(id: "a", url: "https://x.example/", lastActiveMs: 5),
      DeckDuplicates.Candidate(id: "b", url: "https://x.example/#", lastActiveMs: 9),
      DeckDuplicates.Candidate(id: "c", url: "https://x.example", lastActiveMs: 1),
      DeckDuplicates.Candidate(id: "d", url: "https://y.example/", lastActiveMs: 3),
      DeckDuplicates.Candidate(id: "e", url: "", lastActiveMs: 4),
      DeckDuplicates.Candidate(id: "f", url: "", lastActiveMs: 6),
    ]
    #expect(DeckDuplicates.ids(in: candidates, selected: nil) == ["a", "c"])
    #expect(DeckDuplicates.ids(in: candidates, selected: "c") == ["a", "b"])
    #expect(DeckDuplicates.ids(in: candidates, selected: "d") == ["a", "c"])
  }

  @Test func `ties keep the earlier tab and app routes are never duplicates of each other`() {
    let tied = [
      DeckDuplicates.Candidate(id: "first", url: "https://x.example/", lastActiveMs: 7),
      DeckDuplicates.Candidate(id: "second", url: "https://x.example/", lastActiveMs: 7),
      DeckDuplicates.Candidate(id: "inbox", url: "https://app.example/#/inbox", lastActiveMs: 1),
      DeckDuplicates.Candidate(id: "sent", url: "https://app.example/#/sent", lastActiveMs: 2),
    ]
    #expect(DeckDuplicates.ids(in: tied, selected: nil) == ["second"])
  }

  @Test func `tabs on different screens of one web app are never duplicates of each other`() {
    let candidates = [
      DeckDuplicates.Candidate(id: "inbox", url: "https://mail.example/mail/u/0/#inbox", lastActiveMs: 9),
      DeckDuplicates.Candidate(id: "spam", url: "https://mail.example/mail/u/0/#spam", lastActiveMs: 5),
      DeckDuplicates.Candidate(id: "mail", url: "https://mail.example/mail/u/0/#inbox/FMfcgz", lastActiveMs: 4),
      DeckDuplicates.Candidate(id: "copy", url: "https://mail.example/mail/u/0/#inbox", lastActiveMs: 2),
      DeckDuplicates.Candidate(id: "anchor", url: "https://wiki.example/Cat#History", lastActiveMs: 3),
      DeckDuplicates.Candidate(id: "article", url: "https://wiki.example/Cat", lastActiveMs: 1),
    ]
    #expect(DeckDuplicates.ids(in: candidates, selected: "inbox") == ["copy"])
    #expect(DeckDuplicates.ids(in: Array(candidates.prefix(3)), selected: "inbox").isEmpty)
  }

  @Test func `a pinned copy is held open and every unpinned copy of that page closes`() {
    let candidates = [
      DeckDuplicates.Candidate(id: "pinned", url: "https://x.example/", lastActiveMs: 1, held: true),
      DeckDuplicates.Candidate(id: "loose", url: "https://x.example/", lastActiveMs: 9),
      DeckDuplicates.Candidate(id: "alone", url: "https://y.example/", lastActiveMs: 2, held: true),
    ]
    #expect(DeckDuplicates.ids(in: candidates, selected: nil) == ["loose"])
    #expect(DeckDuplicates.ids(in: candidates, selected: "loose").isEmpty)
  }

  @Test func `the deck counts duplicate normal tabs and ignores incognito copies`() {
    let (_, source, deck) = Self.fixture(Self.duplicates, selected: "b")
    #expect(source.duplicateTabIDs() == ["a", "c"])
    #expect(deck.duplicateCount == 2)
    #expect(deck.duplicateTabCount == 2)
  }

  @Test func `closing duplicates keeps the selected copy, plays an impact and offers undo`() throws {
    let (app, _, deck) = Self.fixture(Self.duplicates, selected: "b")
    deck.closeDuplicates()
    #expect(deck.tabs.map(\.id) == ["b", "d"])
    #expect(deck.duplicateCount == 0)
    #expect(app.tabs.selectedId == "b")
    #expect(app.tabs.tabs.contains { $0.id == "p" })
    #expect(app.haptics.played.last == .impact)
    let toast = try #require(app.toasts.current)
    #expect(toast.title == "Closed 2 Duplicate Tabs")
    #expect(toast.action?.title == DeckCopy.undo)
  }

  @Test func `undo reopens every closed duplicate and gives selection back to the kept tab`() throws {
    let (app, _, deck) = Self.fixture(Self.duplicates, selected: "b")
    deck.closeDuplicates()
    let undo = try #require(app.toasts.current?.action)
    undo.perform()
    #expect(deck.tabs.count == 4)
    #expect(deck.tabs.map(\.url).filter { $0.hasPrefix("https://dup.example") }.count == 3)
    #expect(app.tabs.selectedId == "b")
    #expect(deck.duplicateCount == 2)
    #expect(deck.recentlyClosed.isEmpty)
  }

  @Test func `closing duplicates with none open does nothing and shows no toast`() {
    let (app, _, deck) = Self.fixture(Self.plain, selected: "t2")
    #expect(deck.duplicateCount == 0)
    deck.closeDuplicateTabs()
    #expect(deck.tabs.count == 4)
    #expect(app.toasts.current == nil)
    #expect(app.haptics.played.isEmpty)
  }

  @Test func `recently closed lists normal tabs newest first and never incognito ones`() {
    let (_, _, deck) = Self.fixture(Self.plain, selected: "t3")
    #expect(deck.recentlyClosed.isEmpty)
    deck.close("t1")
    deck.close("t2")
    deck.close("p1")
    #expect(deck.recentlyClosed.map(\.id) == ["t2", "t1"])
    #expect(deck.recentlyClosed.map(\.title) == ["Tab 2", "Tab 1"])
    #expect(deck.recentlyClosed.allSatisfy { !$0.isPrivate })
  }

  @Test func `reopening one recently closed tab brings back that tab, not the last one, and focuses it`() throws {
    let (app, source, deck) = Self.fixture(Self.plain, selected: "t3")
    deck.close("t1")
    deck.close("t2")
    let first = try #require(deck.recentlyClosed.last)
    #expect(first.id == "t1")
    deck.reopenClosed(first)
    #expect(deck.recentlyClosed.map(\.id) == ["t2"])
    #expect(deck.snapshot.canReopen)
    let reopenedID = source.currentID(for: "t1")
    #expect(reopenedID != "t1")
    let reopened = try #require(deck.tabs.first { $0.id == reopenedID })
    #expect(reopened.url == "https://example.com/1")
    #expect(reopened.title == "Tab 1")
    let index = try #require(deck.tabs.firstIndex(of: reopened))
    #expect(deck.scroll.target == Double(index))
    #expect(app.haptics.played.last == .commit)
    deck.undoClose(refocus: nil)
    #expect(deck.recentlyClosed.isEmpty)
    #expect(!deck.snapshot.canReopen)
  }

  @Test func `reopening an unknown closed tab changes nothing`() {
    let (app, source, deck) = Self.fixture(Self.plain, selected: "t3")
    #expect(!source.reopenClosed(ids: ["missing"], selecting: nil))
    deck.reopenClosed(DeckTab(id: "missing", url: "https://example.com/", title: "", host: "", isPrivate: false))
    #expect(deck.tabs.count == 4)
    #expect(app.haptics.played.isEmpty)
  }

  @Test func `reopening from the incognito side flips back to normal tabs`() throws {
    let (_, _, deck) = Self.fixture(Self.plain, selected: "t3")
    deck.close("t4")
    deck.switchSide(to: .incognito)
    let closed = try #require(deck.recentlyClosed.first)
    deck.reopenClosed(closed)
    #expect(deck.side == .normal)
    #expect(deck.tabs.contains { $0.url == "https://example.com/4" })
  }

  static let work = DeckSpace(id: "work", name: "Work", look: SpaceLook(preset: .blue))
  static let home = DeckSpace(id: "home", name: "Home", look: SpaceLook(preset: .plum))

  @Test func `reopening a closed tab from another space switches to that space and focuses it there`() throws {
    var tabs = Self.plain.filter { !$0.isPrivate }
    tabs[0].spaceId = Self.home.id
    let (_, source, deck) = Self.fixture(tabs, selected: "t3", spaces: [Self.work, Self.home])
    #expect(deck.snapshot.currentSpaceId == Self.work.id)
    let closedInHome = source.perform(.close(ids: ["t1"]))
    #expect(closedInHome)
    deck.refresh()
    let closed = try #require(deck.recentlyClosed.first)
    #expect(closed.spaceId == Self.home.id)
    deck.reopenClosed(closed)
    #expect(deck.snapshot.currentSpaceId == Self.home.id)
    let reopenedID = source.currentID(for: "t1")
    let reopened = try #require(deck.tabs.first { $0.id == reopenedID })
    #expect(reopened.spaceId == Self.home.id)
    let index = try #require(deck.tabs.firstIndex(of: reopened))
    #expect(deck.scroll.target == Double(index))
  }

  @Test func `a failed restore keeps the closed tab listed so it can be retried`() throws {
    let (app, source, deck) = Self.fixture(Self.plain, selected: "t3", refusing: true)
    let core = try #require(app.core as? RefusingCore)
    deck.close("t1")
    let closed = try #require(deck.recentlyClosed.first)
    core.refusesOpen.withLock { $0 = true }
    let refusedRestore = source.reopenClosed(ids: [closed.id], selecting: nil)
    #expect(!refusedRestore)
    deck.reopenClosed(closed)
    #expect(source.recentlyClosed(limit: 10).map(\.id) == ["t1"])
    #expect(deck.snapshot.canReopen)
    core.refusesOpen.withLock { $0 = false }
    deck.reopenClosed(closed)
    #expect(deck.recentlyClosed.isEmpty)
    #expect(deck.tabs.contains { $0.url == "https://example.com/1" })
  }

  @Test func `closing duplicates counts and remembers only the tabs that really closed`() throws {
    let (app, source, deck) = Self.fixture(Self.duplicates, selected: "b", refusing: true)
    let core = try #require(app.core as? RefusingCore)
    core.refusedCloses.withLock { $0 = ["c"] }
    #expect(source.duplicateTabIDs() == ["a", "c"])
    deck.closeDuplicates()
    #expect(app.tabs.tabs.contains { $0.id == "c" })
    #expect(!app.tabs.tabs.contains { $0.id == "a" })
    #expect(deck.recentlyClosed.map(\.id) == ["a"])
    let toast = try #require(app.toasts.current)
    #expect(toast.title == TabCleanupCopy.closedDuplicates(1))
    let undo = try #require(toast.action)
    undo.perform()
    #expect(deck.recentlyClosed.isEmpty)
    #expect(deck.tabs.count == 4)
  }
}
