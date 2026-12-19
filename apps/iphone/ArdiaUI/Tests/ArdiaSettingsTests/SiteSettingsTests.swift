import ArdiaShell
import Testing
@testable import ArdiaSettings

@Suite struct SiteSettingsTests {
  @Test func websitesMergeStoredHostsAndExcludePrivatePages() throws {
    let services = DemoSettingsServices()
    services.trustedHosts = ["www.example.com", "other.test"]
    services.sitePermissions = [SitePermissionRow(host: "example.com", kinds: ["camera"])]
    services.siteEntries = ["zoom.test": SiteEntry(pageZoom: 1.5)]
    var page = PageMenuFacts(url: "https://example.com/", title: "", isWebPage: true, site: SiteFacts(host: "example.com"))
    let current = try #require(page.currentSite)
    #expect(services.siteTargets(current: current, matching: "") == [.current(current), .saved("other.test"), .saved("zoom.test")])
    #expect(services.siteTargets(current: current, matching: " ZOOM ") == [.saved("zoom.test")])
    page.site.host = "private.test"
    page.isPrivate = true
    #expect(services.siteTargets(current: page.currentSite, matching: "") == [.saved("example.com"), .saved("other.test"), .saved("zoom.test")])
  }

  @Test func savedSiteChangesStayOnTheChosenHost() {
    let services = DemoSettingsServices()
    services.trustedHosts = ["example.com", "other.test"]
    services.performSavedSiteAction(.setBlockers(true), host: "news.example.com")
    #expect(services.trustedHosts == ["example.com", "other.test"])
    services.performSavedSiteAction(.setBlockers(true), host: "example.com")
    services.performSavedSiteAction(.setDesktopSite(true), host: "example.com")
    services.performSavedSiteAction(.setNightShade(true), host: "example.com")
    services.performSavedSiteAction(.setZoom(percent: 125), host: "example.com")
    #expect(services.trustedHosts == ["other.test"])
    #expect(services.savedSite("example.com", dark: false) == SiteFacts(host: "example.com", nightShade: true, zoomPercent: 125, desktopSite: true))
    #expect(services.savedSite("other.test", dark: false) == SiteFacts(host: "other.test"))
    services.performSavedSiteAction(.setZoom(percent: 100), host: "example.com")
    #expect(services.siteEntries["example.com"] == SiteEntry(desktopSite: true, nightShade: .always))
  }

  @Test func deletingSavedSiteClearsSettingsTrustAndPermissions() async {
    let services = DemoSettingsServices()
    services.siteEntries = [
      "example.com": SiteEntry(pageZoom: 1.25, desktopSite: true, nightShade: .always),
      "keep.test": SiteEntry(pageZoom: 1.5),
    ]
    services.trustedHosts = ["www.example.com", "keep.test"]
    services.sitePermissions = [
      SitePermissionRow(host: "www.example.com", kinds: ["camera", "location"]),
      SitePermissionRow(host: "keep.test", kinds: ["microphone"]),
    ]

    #expect(services.hasSavedSite("example.com"))
    let deleted = await services.deleteSavedSite("www.www.example.com")

    #expect(deleted)
    #expect(!services.hasSavedSite("example.com"))
    #expect(services.siteEntries["example.com"] == nil)
    #expect(services.siteEntries["keep.test"] == SiteEntry(pageZoom: 1.5))
    #expect(services.trustedHosts == ["keep.test"])
    #expect(services.sitePermissions == [SitePermissionRow(host: "keep.test", kinds: ["microphone"])])
    #expect(services.siteTargets(current: nil, matching: "") == [.saved("keep.test")])
    #expect(services.commands == [.revoke(host: "example.com", kind: nil)])
  }

  @Test func deletingSavedSiteStopsWhenTrustedHostWriteFails() async {
    let services = FailingTrustSettingsServices()
    services.siteEntries = ["example.com": SiteEntry(pageZoom: 1.25)]
    services.trustedHosts = ["example.com"]
    services.sitePermissions = [SitePermissionRow(host: "example.com", kinds: ["camera"])]

    let deleted = await services.deleteSavedSite("example.com")

    #expect(!deleted)
    #expect(services.siteEntries["example.com"] == SiteEntry(pageZoom: 1.25))
    #expect(services.trustedHosts == ["example.com"])
    #expect(services.sitePermissions == [SitePermissionRow(host: "example.com", kinds: ["camera"])])
    #expect(services.commands.isEmpty)
  }
}

private final class FailingTrustSettingsServices: SettingsServices {
  let inner = DemoSettingsServices()
  var offers: SettingsOffers { inner.offers }
  var sync: SyncSummary { inner.sync }
  var connect: ConnectProgress { inner.connect }
  var scanner: ScannerState { inner.scanner }
  var passwords: PasswordsState { inner.passwords }
  var notifications: NotificationsState { inner.notifications }
  var filterLists: [FilterListRow] { inner.filterLists }
  var myFilters: String { inner.myFilters }
  var trustedHosts: [String] {
    get { inner.trustedHosts }
    set { inner.trustedHosts = newValue }
  }
  var siteEntries: [String: SiteEntry] {
    get { inner.siteEntries }
    set { inner.siteEntries = newValue }
  }
  var sitePermissions: [SitePermissionRow] {
    get { inner.sitePermissions }
    set { inner.sitePermissions = newValue }
  }
  var engines: [SearchEngineRow] { inner.engines }
  var syncedEngine: String? { inner.syncedEngine }
  var appIcon: AppIcon { inner.appIcon }
  var appVersion: String { inner.appVersion }
  var isBusy: Set<SettingsBusy> { inner.isBusy }
  var listRefusal: String? { inner.listRefusal }
  var themes: (any ThemeMaker)? { inner.themes }
  var macTheme: (Bool) -> SavedTheme? { inner.macTheme }
  var commands: [SettingsCommand] { inner.commands }

  func value(_ key: SettingsKey) -> SettingsValue { inner.value(key) }
  func set(_ key: SettingsKey, to value: SettingsValue) { inner.set(key, to: value) }
  func updateSite(_ host: String, _ change: (inout SiteEntry) -> Void) { inner.updateSite(host, change) }
  func setTrustedHosts(_ hosts: [String]) -> Bool { false }
  func checkPhrase(_ text: String) -> PhraseStatus { inner.checkPhrase(text) }
  func run(_ command: SettingsCommand) async -> Bool { await inner.run(command) }
}
