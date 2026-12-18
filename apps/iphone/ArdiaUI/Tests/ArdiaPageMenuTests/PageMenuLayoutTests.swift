import CoreGraphics
import ArdiaShell
import Testing
@testable import ArdiaPageMenu

@Suite struct PageMenuLayoutTests {
  let mac = SendDevice(id: "mac", name: "MacBook Pro", kind: .mac)

  func facts(_ change: (inout PageMenuFacts) -> Void = { _ in }) -> PageMenuFacts {
    var facts = PageMenuFacts(url: "https://example.com/a/b?q=1", title: "Example", isWebPage: true, site: SiteFacts(host: "example.com"))
    change(&facts)
    return facts
  }

  func rows(_ facts: PageMenuFacts) -> [PageMenuRow] {
    PageMenuLayout.groups(for: facts).flatMap(\.self)
  }

  @Test(arguments: [
    (CGFloat(354), CGFloat(1), 4),
    (CGFloat(354), CGFloat(1.6), 4),
    (CGFloat(354), CGFloat(2), 2),
    (CGFloat(354), CGFloat(53.0 / 17.0), 2),
    (CGFloat(354), CGFloat(4.5), 1),
    (CGFloat(700), CGFloat(1), 4),
  ])
  func tileColumnsFollowWidthAndTextSize(width: CGFloat, scale: CGFloat, expected: Int) {
    #expect(PageMenuLayout.tileColumns(available: width, captions: PageMenuTile.allCases.map(\.title), fontScale: scale) == expected)
  }

  @Test func popOutVideoAndTranslateStayOutOfThePageMenuList() {
    let page = facts {
      $0.canPopOutVideo = true
      $0.translateOffered = true
      $0.translateLanguage = "English"
    }
    #expect(PageMenuLayout.groups(for: page) == [[.siteSettings]])
    #expect(PageMenuLayout.closesMenu(.translate))
    #expect(facts().translateAsks)
  }

  @Test func siteSettingsRequireAWebHost() {
    #expect(PageMenuLayout.groups(for: facts()) == [[.siteSettings]])
    #expect(PageMenuLayout.groups(for: facts { $0.site.host = "" }).isEmpty)
  }

  @Test func siteSettingsStayWithTheOriginalTabHostAndPrivacyMode() throws {
    let source = DemoPageMenuSource(facts: facts { $0.tabID = "first" })
    let site = try #require(source.facts?.currentSite)
    source.perform(.setBlockers(false), for: site)
    source.facts?.site.host = "other.example.com"
    source.perform(.revoke(.camera), for: site)
    source.facts?.site.host = site.host
    source.facts?.tabID = "second"
    source.perform(.setDesktopSite(true), for: site)
    source.facts?.tabID = site.tabID
    source.facts?.isPrivate = true
    source.perform(.setZoom(percent: 125), for: site)
    let privateSite = try #require(source.facts?.currentSite)
    source.perform(.revoke(.camera), for: privateSite)
    source.perform(.setBlockers(true), for: privateSite)
    source.perform(.setNightShade(true), for: privateSite)
    source.perform(.translate, for: privateSite)
    #expect(source.performed == [.setBlockers(false), .setNightShade(true), .translate])
  }

  @Test func oneDeviceSendsDirectlyAndSeveralOfferAMenu() {
    let one = rows(facts { $0.sync = .paired(devices: [mac], isPinned: false) })
    #expect(one.contains(.sendTo(mac)))
    let imac = SendDevice(id: "imac", name: "iMac", kind: .mac)
    let two = rows(facts { $0.sync = .paired(devices: [mac, imac], isPinned: false) })
    #expect(two.contains(.sendToDevices([mac, imac])))
  }

  @Test func privateTabsNeverSendOrAddToHomeScreen() {
    let items = rows(facts {
      $0.isPrivate = true
      $0.canAddToHomeScreen = true
      $0.sync = .paired(devices: [mac], isPinned: false)
    })
    #expect(!items.contains(.sendTo(mac)))
    #expect(!items.contains(.addToHomeScreen))
  }

  @Test func startPageHasNoRows() {
    #expect(PageMenuLayout.groups(for: facts { $0.isWebPage = false }).isEmpty)
  }

  @Test func printOnlyWhenShareLacksIt() {
    let items = rows(facts {
      $0.canPrint = true
      $0.shareOffersPrint = false
    })
    #expect(items.contains(.print))
    #expect(!rows(facts { $0.canPrint = true }).contains(.print))
  }

  @Test func titleSplitsHostFromPath() {
    let parts = PageMenuLayout.titleParts(url: "https://example.com/a/b?q=1", title: "Example", isWebPage: true)
    #expect(parts.host == "example.com")
    #expect(parts.rest == "/a/b?q=1")
    #expect(PageMenuLayout.titleParts(url: "https://example.com/", title: "", isWebPage: true).rest == "")
    #expect(PageMenuLayout.titleParts(url: "", title: "Start Page", isWebPage: false).host == "Start Page")
  }

  @Test func zoomStepsClampAtTheEnds() {
    let steps = SiteFacts.standardZoomSteps
    #expect(PageMenuLayout.nextZoom(100, steps: steps, up: true) == 115)
    #expect(PageMenuLayout.nextZoom(100, steps: steps, up: false) == 85)
    #expect(PageMenuLayout.nextZoom(300, steps: steps, up: true) == 300)
    #expect(PageMenuLayout.nextZoom(50, steps: steps, up: false) == 50)
    #expect(PageMenuLayout.nextZoom(110, steps: steps, up: true) == 115)
  }

  @Test func feedbackActionsKeepTheMenuOpen() {
    #expect(!PageMenuLayout.closesMenu(.copyLink))
    #expect(!PageMenuLayout.closesMenu(.togglePin))
    #expect(!PageMenuLayout.closesMenu(.setZoom(percent: 125)))
    #expect(PageMenuLayout.closesMenu(.setBlockers(false)))
    #expect(PageMenuLayout.runsAfterDismissal(.share))
    #expect(!PageMenuLayout.runsAfterDismissal(.reload))
  }

  @Test func demoSourceAppliesSiteChanges() {
    let source = DemoPageMenuSource()
    source.perform(.setNightShade(true))
    source.perform(.revoke(.camera))
    source.perform(.togglePin)
    #expect(source.facts?.site.nightShade == true)
    #expect(source.facts?.site.permissions == [.location])
    #expect(source.facts.map(PageMenuLayout.isPinned) == true)
    #expect(source.performed.count == 3)
  }

  @Test func pinOnlyPinsAndSaysWhenAlreadyPinned() {
    let source = DemoPageMenuSource()
    source.perform(.togglePin)
    source.perform(.togglePin)
    #expect(source.facts.map(PageMenuLayout.isPinned) == true)
    #expect(PageMenuLayout.pinFeedback(wasPinned: false) == "Pinned to Mac")
    #expect(PageMenuLayout.pinFeedback(wasPinned: true) == "Already Pinned to Mac")
  }

  @Test func pinWithoutSyncClosesTheMenuToOfferSetUp() {
    #expect(PageMenuLayout.pinNeedsSync(facts { $0.sync = .notPaired }))
    #expect(!PageMenuLayout.pinNeedsSync(facts { $0.sync = .paired(devices: [], isPinned: false) }))
    #expect(PageMenuLayout.showsPin(facts { $0.sync = .notPaired }))
  }

  @Test func addToHomeScreenShowsOnlyWhenTheBuildCanAddAndRunsAfterTheMenu() {
    #expect(!rows(facts()).contains(.addToHomeScreen))
    let items = rows(facts { $0.canAddToHomeScreen = true })
    #expect(items.contains(.addToHomeScreen))
    #expect(!rows(facts { $0.canAddToHomeScreen = true; $0.isPrivate = true }).contains(.addToHomeScreen))
    #expect(PageMenuLayout.runsAfterDismissal(.addToHomeScreen))
  }

  @Test func openInAppPrecedesDefaultBrowserWhenThePageHasAnApp() {
    #expect(!rows(facts()).contains(.openInApp))
    let groups = PageMenuLayout.groups(for: facts { $0.hasApp = true; $0.offersDefaultBrowser = true })
    #expect(groups == [[.openInApp, .openInDefaultBrowser, .siteSettings]])
    #expect(rows(facts { $0.hasApp = true; $0.isPrivate = true }).contains(.openInApp))
    #expect(!rows(facts { $0.hasApp = true; $0.isWebPage = false }).contains(.openInApp))
    #expect(PageMenuLayout.closesMenu(.openInApp))
  }

  @Test func hideDistractingItemsShowsOnlyWhenThePageCanHideItems() {
    #expect(!rows(facts()).contains(.hideDistractingItems))
    let items = rows(facts { $0.canHideItems = true })
    #expect(items.contains(.hideDistractingItems))
    #expect(PageMenuRow.hideDistractingItems.title == "Hide Distracting Items")
    #expect(rows(facts { $0.canHideItems = true; $0.isPrivate = true }).contains(.hideDistractingItems))
    #expect(PageMenuLayout.groups(for: facts { $0.canHideItems = true; $0.isWebPage = false }).isEmpty)
  }

  @Test func hideDistractingItemsSitsBeforeSiteSettingsAndShowHiddenLivesInSiteSettings() {
    let items = rows(facts { $0.canHideItems = true; $0.hiddenItemCount = 2 })
    #expect(items.suffix(2) == [.hideDistractingItems, .siteSettings])
    #expect(!items.contains(.showHiddenItems(count: 2)))
  }

  @Test func hideDistractingItemsStartsAfterTheMenuCloses() {
    #expect(PageMenuLayout.closesMenu(.hideDistractingItems))
    #expect(PageMenuLayout.runsAfterDismissal(.hideDistractingItems))
  }

  @Test func showHiddenItemsTitleAndActionMetadataStayConsistent() {
    #expect(PageMenuRow.showHiddenItems(count: 3).title == "Show Hidden Items (3)")
    #expect(PageMenuLayout.closesMenu(.showHiddenItems))
    #expect(!PageMenuLayout.runsAfterDismissal(.showHiddenItems))
  }

  @Test func readingListRowFollowsWhetherThePageIsSaved() {
    #expect(!PageMenuLayout.groups(for: facts()).flatMap(\.self).contains(.readingList(isSaved: false)))
    let add = PageMenuLayout.groups(for: facts { $0.readingList = .offered(isSaved: false) }).flatMap(\.self)
    #expect(add == [.readingList(isSaved: false), .siteSettings])
    #expect(PageMenuRow.readingList(isSaved: false).title == "Add to Reading List")
    let remove = PageMenuLayout.groups(for: facts { $0.readingList = .offered(isSaved: true) }).flatMap(\.self)
    #expect(remove.contains(.readingList(isSaved: true)))
    #expect(PageMenuRow.readingList(isSaved: true).title == "Remove from Reading List")
  }

  @Test func privateAndStartPagesNeverOfferTheReadingList() {
    #expect(!PageMenuLayout.groups(for: facts { $0.readingList = .offered(isSaved: false); $0.isPrivate = true }).flatMap(\.self).contains(.readingList(isSaved: false)))
    #expect(PageMenuLayout.groups(for: facts { $0.readingList = .offered(isSaved: false); $0.isWebPage = false }).isEmpty)
  }

  @Test func readingListKeepsTheMenuOpenWithInlineFeedback() {
    #expect(!PageMenuLayout.closesMenu(.toggleReadingList))
    #expect(PageMenuLayout.readingListFeedback(wasSaved: false) == "Saved to Reading List")
    #expect(PageMenuLayout.readingListFeedback(wasSaved: true) == "Removed from Reading List")
    #expect(PageMenuLayout.isSavedForLater(facts { $0.readingList = .offered(isSaved: true) }))
    #expect(!PageMenuLayout.isSavedForLater(facts { $0.readingList = .notOffered }))
  }

  @Test func demoSourceTogglesTheReadingListAndClearsHiddenItems() {
    let source = DemoPageMenuSource(facts: facts { $0.readingList = .offered(isSaved: false); $0.hiddenItemCount = 2 })
    source.perform(.toggleReadingList)
    #expect(source.facts.map(PageMenuLayout.isSavedForLater) == true)
    source.perform(.showHiddenItems)
    #expect(source.facts?.hiddenItemCount == 0)
  }

  @Test func allActionsAppearDirectlyWithoutMoreExpander() {
    let page = facts {
      $0.readingList = .offered(isSaved: false)
      $0.canHideItems = true
      $0.hiddenItemCount = 1
    }
    #expect(PageMenuLayout.groups(for: page) == [[
      .readingList(isSaved: false),
      .hideDistractingItems,
      .siteSettings,
    ]])
  }

  @Test func nightShadeKeepsTheMenuOpen() {
    #expect(!PageMenuLayout.closesMenu(.setNightShade(true)))
    #expect(!PageMenuLayout.closesMenu(.revoke(.camera)))
  }
}
