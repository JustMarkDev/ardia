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
}
