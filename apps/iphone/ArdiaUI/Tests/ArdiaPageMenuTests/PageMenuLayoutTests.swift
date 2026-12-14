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

  @Test func plainPageShowsSiteSettings() {
    #expect(PageMenuLayout.groups(for: facts()) == [[.siteSettings]])
  }

  @Test func oneDeviceSendsDirectlyAndSeveralOfferAMenu() {
    let one = PageMenuLayout.groups(for: facts { $0.sync = .paired(devices: [mac], isPinned: false) })
    #expect(one.first?.contains(.sendTo(mac)) == true)
    let imac = SendDevice(id: "imac", name: "iMac", kind: .mac)
    let two = PageMenuLayout.groups(for: facts { $0.sync = .paired(devices: [mac, imac], isPinned: false) })
    #expect(two.first?.contains(.sendToDevices([mac, imac])) == true)
  }

  @Test func privateTabsNeverSendOrAddToHomeScreen() {
    let rows = PageMenuLayout.groups(for: facts {
      $0.isPrivate = true
      $0.canAddToHomeScreen = true
      $0.sync = .paired(devices: [mac], isPinned: false)
    }).flatMap { $0 }
    #expect(!rows.contains(.sendTo(mac)))
    #expect(!rows.contains(.addToHomeScreen))
  }

  @Test func startPageHasNoRows() {
    #expect(PageMenuLayout.groups(for: facts { $0.isWebPage = false }).isEmpty)
  }

  @Test func printOnlyWhenShareLacksIt() {
    let rows = PageMenuLayout.groups(for: facts {
      $0.canPrint = true
      $0.shareOffersPrint = false
    }).flatMap { $0 }
    #expect(rows.contains(.print))
    #expect(!PageMenuLayout.groups(for: facts { $0.canPrint = true }).flatMap { $0 }.contains(.print))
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

  @Test func translateRowFollowsTheFacts() {
    let offered = PageMenuLayout.groups(for: facts { $0.translateOffered = true; $0.translateLanguage = "English" }).flatMap(\.self)
    #expect(offered.contains(.translate(language: "English")))
    #expect(offered.first { $0 == .translate(language: "English") }?.title == "Translate to English")
    #expect(!PageMenuLayout.groups(for: facts()).flatMap(\.self).contains(.translate(language: nil)))
    #expect(PageMenuLayout.closesMenu(.translate))
    #expect(facts().translateAsks)
  }

  @Test func addToHomeScreenShowsOnlyWhenTheBuildCanAddAndRunsAfterTheMenu() {
    #expect(!PageMenuLayout.groups(for: facts()).flatMap(\.self).contains(.addToHomeScreen))
    let rows = PageMenuLayout.groups(for: facts { $0.canAddToHomeScreen = true }).flatMap(\.self)
    #expect(rows.contains(.addToHomeScreen))
    #expect(!PageMenuLayout.groups(for: facts { $0.canAddToHomeScreen = true; $0.isPrivate = true }).flatMap(\.self).contains(.addToHomeScreen))
    #expect(PageMenuLayout.runsAfterDismissal(.addToHomeScreen))
  }

  @Test func openInAppPrecedesDefaultBrowserWhenThePageHasAnApp() {
    #expect(!PageMenuLayout.groups(for: facts()).flatMap(\.self).contains(.openInApp))
    let groups = PageMenuLayout.groups(for: facts { $0.hasApp = true; $0.offersDefaultBrowser = true })
    #expect(groups == [[.openInApp, .openInDefaultBrowser, .siteSettings]])
    #expect(PageMenuLayout.groups(for: facts { $0.hasApp = true; $0.isPrivate = true }).flatMap(\.self).contains(.openInApp))
    #expect(!PageMenuLayout.groups(for: facts { $0.hasApp = true; $0.isWebPage = false }).flatMap(\.self).contains(.openInApp))
    #expect(PageMenuLayout.closesMenu(.openInApp))
  }

  @Test func hideDistractingItemsShowsOnlyWhenThePageCanHideItems() {
    #expect(!PageMenuLayout.groups(for: facts()).flatMap(\.self).contains(.hideDistractingItems))
    let rows = PageMenuLayout.groups(for: facts { $0.canHideItems = true }).flatMap(\.self)
    #expect(rows == [.hideDistractingItems, .siteSettings])
    #expect(PageMenuRow.hideDistractingItems.title == "Hide Distracting Items")
    #expect(PageMenuLayout.groups(for: facts { $0.canHideItems = true; $0.isPrivate = true }).flatMap(\.self).contains(.hideDistractingItems))
    #expect(PageMenuLayout.groups(for: facts { $0.canHideItems = true; $0.isWebPage = false }).isEmpty)
  }

  @Test func duoLayoutsLeaveOutHideDistractingItems() {
    let offered = facts { $0.canHideItems = true; $0.hiddenItemCount = 2 }
    #expect(PageMenuLayout.fitting(offered, isDuo: false) == offered)
    let rows = PageMenuLayout.groups(for: PageMenuLayout.fitting(offered, isDuo: true)).flatMap(\.self)
    #expect(!rows.contains(.hideDistractingItems))
    #expect(rows.contains(.showHiddenItems(count: 2)))
  }

  @Test func hideDistractingItemsStartsAfterTheMenuCloses() {
    #expect(PageMenuLayout.closesMenu(.hideDistractingItems))
    #expect(PageMenuLayout.runsAfterDismissal(.hideDistractingItems))
  }

  @Test func showHiddenItemsAppearsWithItsCountOnlyWhenSomethingIsHidden() {
    #expect(!PageMenuLayout.groups(for: facts { $0.canHideItems = true }).flatMap(\.self).contains(.showHiddenItems(count: 0)))
    let rows = PageMenuLayout.groups(for: facts { $0.canHideItems = true; $0.hiddenItemCount = 3 }).flatMap(\.self)
    #expect(rows == [.hideDistractingItems, .showHiddenItems(count: 3), .siteSettings])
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

  @Test func everythingOrdersTheNewRowsBeforeSiteSettings() {
    let rows = PageMenuLayout.groups(for: facts {
      $0.readingList = .offered(isSaved: false)
      $0.translateOffered = true
      $0.canHideItems = true
      $0.hiddenItemCount = 1
    }).flatMap(\.self)
    #expect(rows == [.readingList(isSaved: false), .translate(language: nil), .hideDistractingItems, .showHiddenItems(count: 1), .siteSettings])
  }

  @Test func nightShadeKeepsTheMenuOpen() {
    #expect(!PageMenuLayout.closesMenu(.setNightShade(true)))
    #expect(!PageMenuLayout.closesMenu(.revoke(.camera)))
  }
}
