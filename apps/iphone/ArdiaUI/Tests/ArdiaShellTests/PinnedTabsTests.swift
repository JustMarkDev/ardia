import Testing
@testable import ArdiaShell

struct PinnedTabsTests {
  private func snapshot(_ tabs: [CoreTab]) -> CoreTabsSnapshot {
    CoreTabsSnapshot(revision: 1, tabs: tabs, selectedId: tabs.last?.id)
  }

  private func tab(_ id: String, _ url: String, isPrivate: Bool = false) -> CoreTab {
    CoreTab(id: id, url: url, title: "", isPrivate: isPrivate, lastActiveMs: 0)
  }

  @Test func `a pinned tile finds the tab it opened after that tab redirects`() {
    var pinned = PinnedTabs()
    let music = PinnedLink(key: "music", url: "https://music.apple.com/")
    pinned.remember(music, tab: "t1")
    let redirected = snapshot([tab("t1", "https://music.apple.com/us/new")])
    #expect(pinned.tab(for: music, in: redirected) == "t1")
  }

  @Test func `a pinned tile falls back to an open tab at its address`() {
    let pinned = PinnedTabs()
    let mail = PinnedLink(key: "mail", url: "https://WWW.icloud.com/mail")
    #expect(pinned.tab(for: mail, in: snapshot([tab("t1", "https://www.icloud.com/mail")])) == "t1")
    #expect(pinned.tab(for: mail, in: snapshot([tab("t1", "https://www.icloud.com/mail#inbox")])) == "t1")
    #expect(pinned.tab(for: mail, in: snapshot([tab("t1", "https://www.icloud.com/calendar")])) == nil)
  }

  @Test func `hash routed pins only fall back to a tab on the same route`() {
    let pinned = PinnedTabs()
    let inbox = PinnedLink(key: "inbox", url: "https://mail.example.com/#/inbox")
    let calendar = PinnedLink(key: "calendar", url: "https://mail.example.com/#/calendar")
    let open = snapshot([tab("t1", "https://mail.example.com/#/calendar"), tab("t2", "https://mail.example.com/#/inbox")])
    #expect(pinned.tab(for: inbox, in: open) == "t2")
    #expect(pinned.tab(for: calendar, in: open) == "t1")
    #expect(pinned.tab(for: inbox, in: snapshot([tab("t1", "https://mail.example.com/")])) == nil)
  }

  @Test func `a pin moved to a new address drops the tab it opened at the old one`() {
    var pinned = PinnedTabs()
    let before = PinnedLink(key: "p", url: "https://a.example.com/")
    pinned.remember(before, tab: "t1")
    let open = snapshot([tab("t1", "https://a.example.com/home"), tab("t2", "https://b.example.com/")])
    #expect(pinned.tab(for: before, in: open) == "t1")
    let after = PinnedLink(key: "p", url: "https://b.example.com/")
    #expect(pinned.tab(for: after, in: open) == "t2")
    #expect(pinned.tab(for: after, in: snapshot([tab("t1", "https://a.example.com/home")])) == nil)
    let routed = PinnedLink(key: "p", url: "https://b.example.com/#/next")
    pinned.remember(after, tab: "t2")
    #expect(pinned.tab(for: routed, in: snapshot([tab("t2", "https://b.example.com/")])) == nil)
  }

  @Test func `a closed tab is not reused and incognito tabs are never matched`() {
    var pinned = PinnedTabs()
    let music = PinnedLink(key: "music", url: "https://music.apple.com/")
    pinned.remember(music, tab: "gone")
    #expect(pinned.tab(for: music, in: snapshot([tab("t2", "https://example.com/")])) == nil)
    pinned.remember(music, tab: "private")
    #expect(pinned.tab(for: music, in: snapshot([tab("private", "https://music.apple.com/", isPrivate: true)])) == nil)
  }

  @Test func `folder links track their own tabs`() {
    var pinned = PinnedTabs()
    let first = PinnedLink(key: PinnedLink.folderKey(pin: "social", url: "https://mastodon.social/"), url: "https://mastodon.social/")
    let second = PinnedLink(key: PinnedLink.folderKey(pin: "social", url: "https://bsky.app/"), url: "https://bsky.app/")
    pinned.remember(first, tab: "t1")
    let open = snapshot([tab("t1", "https://mastodon.social/home")])
    #expect(pinned.tab(for: first, in: open) == "t1")
    #expect(pinned.tab(for: second, in: open) == nil)
  }

  @Test func `addresses compare without case or a missing path and keep their fragment unless asked`() {
    #expect(PinnedTabs.addressKey("HTTPS://Example.COM") == "https://example.com/")
    #expect(PinnedTabs.addressKey("https://example.com/a#b") == "https://example.com/a#b")
    #expect(PinnedTabs.addressKey("https://example.com/a#b", keepingFragment: false) == "https://example.com/a")
    #expect(PinnedTabs.addressKey("https://example.com/a#") == "https://example.com/a")
    #expect(PinnedTabs.addressKey("https://example.com/a?b=1") == "https://example.com/a?b=1")
  }

  @Test func `opening a pin twice switches to the first tab instead of opening a copy`() {
    let model = AppModel(core: PreviewCoreServices())
    let link = PinnedLink(key: "example", url: "https://example.com/")
    #expect(model.openPinned(link))
    let first = model.selectedTab?.id
    let count = model.tabs.tabs.count
    model.selectTab(id: nil)
    #expect(model.openPinned(link))
    #expect(model.selectedTab?.id == first)
    #expect(model.tabs.tabs.count == count)
  }

  @Test func `a pin that adopts an already open tab keeps it after that tab redirects`() {
    let model = AppModel(core: PreviewCoreServices(tabs: [tab("t1", "https://example.com/")], selectedId: nil))
    let link = PinnedLink(key: "example", url: "https://example.com/")
    #expect(model.openPinned(link))
    #expect(model.selectedTab?.id == "t1")
    #expect(model.pinnedTabs.tab(for: link, in: snapshot([tab("t1", "https://example.com/signed-in")])) == "t1")
  }

  @Test func `a pin whose open fails stays unpaired and reports the failure`() async {
    let core = PreviewCoreServices(tabs: [tab("t1", "https://ardia.dev/")], selectedId: "t1")
    let model = AppModel(core: core)
    await core.close()
    let link = PinnedLink(key: "example", url: "https://example.com/")
    #expect(!model.openPinned(link))
    #expect(model.pinnedTab(for: link) == nil)
  }

  @Test func `a pin whose tab cannot be selected reports the failure`() async {
    let core = PreviewCoreServices(tabs: [tab("t1", "https://example.com/")], selectedId: nil)
    let model = AppModel(core: core)
    await core.close()
    #expect(!model.openPinned(PinnedLink(key: "example", url: "https://example.com/")))
  }
}
