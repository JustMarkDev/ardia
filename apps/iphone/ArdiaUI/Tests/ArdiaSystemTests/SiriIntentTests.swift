import AppIntents
import ArdiaShell
@testable import ArdiaSystem
import Foundation
import Testing

@testable import ArdiaIntegration

struct BookmarkCatalogTests {
  @Test func theWalkFollowsFoldersSkipsUnsafeEntriesAndStopsOnCycles() async {
    let tree: [String: [BookmarkWalkNode]] = [
      "": [
        BookmarkWalkNode(id: "f1", title: "Work", url: nil),
        BookmarkWalkNode(id: "b1", title: "Docs", url: "https://docs.example/"),
        BookmarkWalkNode(id: "b2", title: "Bad", url: "javascript:alert(1)"),
        BookmarkWalkNode(id: "id with space", title: "Spaced", url: "https://spaced.example/"),
      ],
      "f1": [
        BookmarkWalkNode(id: "b3", title: "", url: "https://me:pw@tracker.example/path"),
        BookmarkWalkNode(id: "b1", title: "Duplicate", url: "https://docs.example/again"),
        BookmarkWalkNode(id: "f1", title: "Loop", url: nil),
      ],
    ]
    var opened: [String] = []
    let found = await BookmarkCatalog.walk(children: { parent in
      opened.append(parent ?? "")
      return tree[parent ?? ""] ?? []
    })
    #expect(found.map(\.id) == ["b1", "b3"])
    #expect(found.map(\.title) == ["Docs", "tracker.example"])
    #expect(found.last?.url == "https://tracker.example/path")
    #expect(opened == ["", "f1"])
  }

  @Test func theWalkIsBounded() async {
    let found = await BookmarkCatalog.walk(
      children: { parent in
        let depth = Int(parent ?? "0") ?? 0
        return [BookmarkWalkNode(id: "\(depth + 1)", title: "", url: nil)]
          + (0..<10).map { BookmarkWalkNode(id: "b\(depth)-\($0)", title: "B", url: "https://b.example/\(depth)/\($0)") }
      },
      bookmarkLimit: 25,
      folderLimit: 100
    )
    #expect(found.count == 25)
    let shallow = await BookmarkCatalog.walk(
      children: { parent in [BookmarkWalkNode(id: "\((Int(parent ?? "0") ?? 0) + 1)", title: "", url: nil)] }, folderLimit: 3)
    #expect(shallow.isEmpty)
  }

  @Test func theCatalogReusesAFreshWalk() async {
    var walks = 0
    var clock = ContinuousClock.now
    let catalog = BookmarkCatalog(
      children: { _ in
        walks += 1
        return [BookmarkWalkNode(id: "b", title: "B", url: "https://b.example/")]
      },
      now: { clock }
    )
    _ = await catalog.bookmarks()
    _ = await catalog.bookmarks()
    #expect(walks == 1)
    clock = clock.advanced(by: BookmarkCatalog.freshness + .seconds(1))
    _ = await catalog.bookmarks()
    #expect(walks == 2)
    catalog.invalidate()
    _ = await catalog.bookmarks()
    #expect(walks == 3)
  }
}

struct IntentActionTests {
  let publicTab = CoreTab(id: "pub", url: "https://news.example/story", title: "Story", isPrivate: false, lastActiveMs: 5)
  let privateTab = CoreTab(id: "priv", url: "https://secret.example/", title: "Secret", isPrivate: true, lastActiveMs: 9)

  func integration(selected: String? = nil, extra: [CoreTab] = []) throws -> (SystemIntegration, AppModel) {
    let core = PreviewCoreServices(tabs: [publicTab, privateTab] + extra, selectedId: selected)
    let model = AppModel(core: core)
    let key = try #require(LinkKey.generate())
    let integration = SystemIntegration(model: model, signer: AppLinkSigner(key: key), indexesSpotlight: false, tabsIndexed: {})
    return (integration, model)
  }

  @Test func privateTabsNeverBecomeEntitiesOrCloseTargets() throws {
    let (integration, model) = try integration()
    #expect(integration.openTabs().map(\.id) == ["pub"])
    #expect(integration.openTabEntity(id: "priv") == nil)
    let forged = TabEntity(id: "priv", title: "Secret", url: URL(string: "https://secret.example/"), lastActiveMs: 9)
    #expect(integration.openTabIDs(for: [forged]).isEmpty)
    #expect(integration.closeTabs(ids: ["priv", "missing"]) == 0)
    #expect(model.tabs.tabs.map(\.id) == ["pub", "priv"])
    #expect(integration.closeTabs(ids: ["pub", "pub"]) == 1)
    #expect(model.tabs.tabs.map(\.id) == ["priv"])
  }

  @Test func siriSeesTabsInTheOrderTheyWereLastUsedNotOpened() async throws {
    let tabs = [
      CoreTab(id: "first", url: "https://first.example/", title: "First", isPrivate: false, lastActiveMs: 900),
      CoreTab(id: "second", url: "https://second.example/", title: "Second", isPrivate: false, lastActiveMs: 200),
      CoreTab(id: "hidden", url: "https://hidden.example/", title: "Hidden", isPrivate: true, lastActiveMs: 1_000),
      CoreTab(id: "third", url: "https://third.example/", title: "Third", isPrivate: false, lastActiveMs: 500),
    ]
    let model = AppModel(core: PreviewCoreServices(tabs: tabs, selectedId: "first"))
    let center = SystemLinkCenter()
    center.install(handler: { _ in }, tabs: SystemIntegration.tabFeed(model))
    let query = TabEntityQuery(center: center)
    #expect(try await query.suggestedEntities().map(\.id) == ["first", "third", "second"])
    #expect(try await query.entities(matching: "example").map(\.id) == ["first", "third", "second"])
    #expect(try await query.entities(for: ["hidden", "second"]).map(\.id) == ["second"])
  }

  @Test func aLockedPhoneListsNoTabsToSiri() async throws {
    let model = AppModel(core: PreviewCoreServices(tabs: [publicTab], selectedId: "pub"))
    let locked = SystemLinkCenter()
    locked.install(handler: { _ in }, tabs: SystemIntegration.tabFeed(model), unlocked: { false })
    let lockedQuery = TabEntityQuery(center: locked)
    #expect(try await lockedQuery.suggestedEntities().isEmpty)
    #expect(try await lockedQuery.entities(matching: "story").isEmpty)
    let unlocked = SystemLinkCenter()
    unlocked.install(handler: { _ in }, tabs: SystemIntegration.tabFeed(model), unlocked: { true })
    let unlockedQuery = TabEntityQuery(center: unlocked)
    #expect(try await unlockedQuery.suggestedEntities().map(\.id) == ["pub"])
    #expect(try await unlockedQuery.entities(matching: "story").map(\.id) == ["pub"])
  }

  @Test func theVisibleTabIsOnlyAnnotatedForANormalPageOnScreen() throws {
    let (_, browsing) = try integration(selected: "pub")
    #expect(SystemIntegration.visibleTab(in: browsing) == EntityIdentifier(for: TabEntity.self, identifier: "pub"))
    let (_, incognito) = try integration(selected: "priv")
    #expect(SystemIntegration.visibleTab(in: incognito) == nil)
    let (_, start) = try integration()
    #expect(SystemIntegration.visibleTab(in: start) == nil)
  }

  @Test func summariesTargetTheVisiblePageButNeverAnIncognitoOne() throws {
    let (onPublic, _) = try integration(selected: "pub")
    #expect(try onPublic.summaryTarget(nil).id == "pub")
    let (onPrivate, _) = try integration(selected: "priv")
    #expect(throws: IntentFailure.privatePage) { try onPrivate.summaryTarget(nil) }
    let (nothing, _) = try integration()
    #expect(throws: IntentFailure.noPage) { try nothing.summaryTarget(nil) }
    let gone = TabEntity(id: "closed", title: "Closed", url: URL(string: "https://closed.example/"), lastActiveMs: 1)
    #expect(throws: IntentFailure.tabGone) { try nothing.summaryTarget(gone) }
  }

  @Test(arguments: ["javascript:alert(1)", "file:///etc/hosts", "data:text/html,hi", "ardiarust://settings", "ftp://example.com/"])
  func newTabsRefuseNonWebURLs(text: String) throws {
    let (integration, model) = try integration()
    let url = try #require(URL(string: text))
    #expect(throws: IntentFailure.notWebPage) { try integration.createTab(url: url, isPrivate: false) }
    #expect(throws: IntentFailure.notWebPage) { try integration.createTab(url: url, isPrivate: true) }
    #expect(model.tabs.tabs.count == 2)
  }

  @Test func newTabsOpenCleanedPagesAndReturnOnlyNormalTabs() throws {
    let (integration, model) = try integration()
    let page = try #require(URL(string: "https://me:pw@docs.example/a"))
    let opened = try integration.createTab(url: page, isPrivate: false)
    #expect(opened?.url?.absoluteString == "https://docs.example/a")
    #expect(model.selectedTab?.url == "https://docs.example/a")
    #expect(model.selectedTab?.isPrivate == false)
    let quiet = try #require(URL(string: "https://quiet.example/"))
    let hidden = try integration.createTab(url: quiet, isPrivate: true)
    #expect(hidden == nil)
    #expect(model.selectedTab?.isPrivate == true)
    #expect(model.isIncognito)
  }

  @Test func bookmarksOpenFromTheCatalogNotFromTheirEntity() async throws {
    let (integration, model) = try integration()
    integration.installBookmarks { _ in
      [
        BookmarkWalkNode(id: "keep", title: "Docs", url: "https://docs.example/"),
        BookmarkWalkNode(id: "evil", title: "Evil", url: "javascript:alert(1)"),
      ]
    }
    try await integration.open(bookmarkID: "keep", inTab: nil)
    #expect(model.selectedTab?.url == "https://docs.example/")
    await #expect(throws: IntentFailure.bookmarkGone) { try await integration.open(bookmarkID: "evil", inTab: nil) }
    await #expect(throws: IntentFailure.bookmarkGone) { try await integration.open(bookmarkID: "bad id\n", inTab: nil) }
  }
}

struct IntentAuthenticationTests {
  @Test func intentsThatReadOrChangeBrowsingDataNeedAnUnlockedPhone() throws {
    var guarded: [any AppIntent.Type] = [
      SummarizePageIntent.self, PageSummarySnippetIntent.self, CloseTabsIntent.self, OpenTabIntent.self, OpenBookmarkIntent.self,
    ]
    if #available(iOS 27.0, macOS 27.0, *) {
      guarded += [
        ClearHistoryIntent.self, BookmarkTabIntent.self, BookmarkURLIntent.self, FindOnPageIntent.self, OpenURLInTabIntent.self,
        OpenSpaceIntent.self,
      ]
    }
    let open = guarded.filter { $0.authenticationPolicy == .alwaysAllowed }.map { String(describing: $0) }
    #expect(open.isEmpty)
  }

  @Test func aFocusCanStillSwitchSpacesWhileThePhoneIsLocked() throws {
    guard #available(iOS 27.0, macOS 27.0, *) else { return }
    #expect(SpaceFocusFilter.authenticationPolicy == .alwaysAllowed)
  }
}

struct SummaryLinesTests {
  @Test func bulletsLoseTheirMarkersAndEmphasis() {
    let text = "- **First** point\n\n• Second point\n  * Third\n1. Numbered stays\n"
    #expect(SummaryLines.parse(text) == ["First point", "Second point", "Third", "1. Numbered stays"])
  }

  @Test func longSummariesAreCapped() {
    let text = (1...20).map { "- Point \($0)" }.joined(separator: "\n")
    #expect(SummaryLines.parse(text).count == SummaryLines.lineLimit)
  }
}
