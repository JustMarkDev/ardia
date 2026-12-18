import Foundation
import Testing
@testable import ArdiaShell

@Suite("Search history queries")
struct SearchHistoryQueryTests {
  @Test(arguments: [
    ("https://www.google.com/search?q=sintra+palace", "sintra palace"),
    ("https://duckduckgo.com/?q=caf%C3%A9&ia=web", "café"),
    ("https://www.bing.com/search?form=x&q=tides", "tides"),
    ("https://www.youtube.com/results?search_query=x", nil),
    ("https://example.com/?q=hidden", nil),
    ("ftp://google.com/?q=x", nil),
    ("https://google.com/search?q=+++", nil),
    ("https://evilgoogle.com/?q=x", nil),
  ] as [(String, String?)])
  func extractsQueries(url: String, query: String?) {
    #expect(SearchHistoryQuery.query(in: url) == query)
  }

  @Test func recentSearchesAreNewestFirstUniqueAndCapped() {
    let visits = [
      SearchHistoryVisit(url: "https://google.com/search?q=one", lastVisitMs: 1),
      SearchHistoryVisit(url: "https://google.com/search?q=two", lastVisitMs: 5),
      SearchHistoryVisit(url: "https://bing.com/search?q=Two", lastVisitMs: 4),
      SearchHistoryVisit(url: "https://example.com/", lastVisitMs: 9),
      SearchHistoryVisit(url: "https://google.com/search?q=three", lastVisitMs: 3),
      SearchHistoryVisit(url: "https://google.com/search?q=four", lastVisitMs: 2),
    ]
    #expect(SearchHistoryQuery.recent(visits) == ["two", "three", "four"])
    #expect(SearchHistoryQuery.urls(matching: "TWO", in: visits) == ["https://google.com/search?q=two", "https://bing.com/search?q=Two"])
  }

  @Test func longQueriesAreCapped() {
    let long = String(repeating: "a", count: 2000)
    #expect(SearchHistoryQuery.query(in: "https://google.com/search?q=\(long)")?.count == SearchHistoryQuery.longestQuery)
  }
}

@Suite("Page translation")
struct PageTranslationTests {
  @Test func buildsGoogleTranslateAddress() throws {
    let page = try #require(URL(string: "https://example.pt/a?b=1&c=2"))
    let url = try #require(PageTranslation.url(translating: page, into: "en"))
    let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
    #expect(url.host() == "translate.google.com")
    #expect(items.first { $0.name == "u" }?.value == "https://example.pt/a?b=1&c=2")
    #expect(items.first { $0.name == "tl" }?.value == "en")
  }

  @Test func refusesNonWebPagesAndBadLanguages() throws {
    #expect(PageTranslation.url(translating: try #require(URL(string: "file:///etc/hosts")), into: "en") == nil)
    #expect(PageTranslation.url(translating: try #require(URL(string: "https://a.example")), into: "en\"><") == nil)
    #expect(PageTranslation.url(translating: try #require(URL(string: "https://a.example")), into: "auto") == nil)
  }

  @Test func remembersTheLanguageChosenOnGoogle() throws {
    #expect(PageTranslation.chosenLanguage(in: try #require(URL(string: "https://example-pt.translate.goog/?_x_tr_sl=auto&_x_tr_tl=fr"))) == "fr")
    #expect(PageTranslation.chosenLanguage(in: try #require(URL(string: "https://translate.google.com/translate?tl=de&u=x"))) == "de")
    #expect(PageTranslation.chosenLanguage(in: try #require(URL(string: "https://example.com/?tl=de"))) == nil)
  }

  @Test func asksInPrivateTabsAndUntilConfirmed() {
    #expect(PageTranslation.asks(isPrivate: true, confirmed: true))
    #expect(PageTranslation.asks(isPrivate: false, confirmed: false))
    #expect(!PageTranslation.asks(isPrivate: false, confirmed: true))
  }

  @Test func systemLanguageHandlesChineseScripts() {
    #expect(PageTranslation.systemLanguage(preferred: ["zh-Hant-TW"]) == "zh-TW")
    #expect(PageTranslation.systemLanguage(preferred: ["zh-Hans-CN"]) == "zh-CN")
    #expect(PageTranslation.systemLanguage(preferred: ["pt-PT"]) == "pt")
    #expect(PageTranslation.systemLanguage(preferred: []) == "en")
  }
}

@Suite("Site store")
struct SiteStoreTests {
  let defaults: UserDefaults
  let suite = "ardia.tests.sites.\(UUID().uuidString)"

  init() throws {
    defaults = try #require(UserDefaults(suiteName: suite))
  }

  @Test func nightShadeOverridesPersistPerNormalizedHost() {
    let store = SiteStore(defaults: defaults)
    store.setNightShade(.always, for: "WWW.Example.com.", isPrivate: false)
    #expect(store.nightShade(for: "example.com", isPrivate: false, default: .disabled) == .always)
    #expect(store.nightShade(for: "other.com", isPrivate: false, default: .automatic) == .automatic)
    let reopened = SiteStore(defaults: defaults)
    #expect(reopened.nightShade(for: "www.example.com", isPrivate: false, default: .disabled) == .always)
    defaults.removePersistentDomain(forName: suite)
  }

  @Test func desktopModeFollowsTheDestinationAndPrivateOverridesExpire() {
    defer { defaults.removePersistentDomain(forName: suite) }
    let store = SiteStore(defaults: defaults)
    store.update("www.example.com", isPrivate: false) { $0.desktopSite = true }
    store.update("example.com", isPrivate: true) { $0.desktopSite = nil }
    store.update("private.test", isPrivate: true) { $0.desktopSite = true }
    #expect(store.entry(for: "example.com", isPrivate: true).desktopSite == nil)
    #expect(store.entry(for: "other.test", isPrivate: false).desktopSite == nil)
    #expect(SiteStore(defaults: defaults).sites == ["example.com": SiteEntry(desktopSite: true)])
    store.endPrivateBrowsing()
    #expect(store.entry(for: "example.com", isPrivate: true).desktopSite == true)
    #expect(store.entry(for: "private.test", isPrivate: true).desktopSite == nil)
  }

  @Test func privateOverridesStayInMemory() {
    let store = SiteStore(defaults: defaults)
    store.setNightShade(.always, for: "example.com", isPrivate: true)
    #expect(store.nightShade(for: "example.com", isPrivate: true, default: .disabled) == .always)
    #expect(store.nightShade(for: "example.com", isPrivate: false, default: .disabled) == .disabled)
    #expect(SiteStore(defaults: defaults).sites.isEmpty)
    store.endPrivateBrowsing()
    #expect(store.nightShade(for: "example.com", isPrivate: true, default: .disabled) == .disabled)
    defaults.removePersistentDomain(forName: suite)
  }

  @Test func keepsOtherSiteFieldsFromTheExpoApp() throws {
    let legacy = #"{"example.com":{"pageZoom":1.25,"nightShade":"weird"},"zoom.example":{"pageZoom":2}}"#
    defaults.set(Data(legacy.utf8), forKey: "browsing.sites")
    let store = SiteStore(defaults: defaults)
    #expect(store.entry(for: "example.com", isPrivate: false).pageZoom == 1.25)
    #expect(store.entry(for: "example.com", isPrivate: false).nightShade == nil)
    store.setNightShade(.disabled, for: "example.com", isPrivate: false)
    #expect(SiteStore(defaults: defaults).entry(for: "example.com", isPrivate: false) == SiteEntry(pageZoom: 1.25, nightShade: .disabled))
    defaults.removePersistentDomain(forName: suite)
  }

  @Test func readsAndRevokesExpoPermissionGrants() throws {
    let legacy = #"[{"origin":"https://meet.google.com","host":"meet.google.com","permissions":["camera","microphone","telepathy"],"grantedAt":10},{"origin":"https://maps.apple.com","host":"maps.apple.com","permissions":["location"],"grantedAt":5}]"#
    defaults.set(Data(legacy.utf8), forKey: "browsing.sitePermissions")
    let store = SiteStore(defaults: defaults)
    #expect(store.grants.map(\.host) == ["maps.apple.com", "meet.google.com"])
    #expect(store.permissions(for: "meet.google.com") == [.camera, .microphone])
    store.revoke(.camera, host: "meet.google.com")
    #expect(store.permissions(for: "meet.google.com") == [.microphone])
    store.revoke(nil, host: "maps.apple.com")
    let reopened = SiteStore(defaults: defaults)
    #expect(reopened.grants.map(\.host) == ["meet.google.com"])
    #expect(reopened.allows([.microphone], origin: "https://meet.google.com"))
    #expect(!reopened.allows([.camera], origin: "https://meet.google.com"))
    defaults.removePersistentDomain(forName: suite)
  }

  @Test func grantsAreCappedDroppingTheOldest() {
    var clock = Date(timeIntervalSince1970: 0)
    let store = SiteStore(defaults: defaults, now: { clock })
    for index in 0...SiteStore.grantLimit {
      clock = Date(timeIntervalSince1970: Double(index))
      store.allow([.location], origin: "https://s\(index).example", host: "s\(index).example")
    }
    #expect(store.grants.count == SiteStore.grantLimit)
    #expect(!store.grants.contains { $0.host == "s0.example" })
    defaults.removePersistentDomain(forName: suite)
  }

  @Test(arguments: [("https", "a.example", 443, "https://a.example"), ("http", "A.example", 8080, "http://a.example:8080"), ("https", "a.example", nil, "https://a.example")] as [(String, String, Int?, String)])
  func originsDropDefaultPorts(scheme: String, host: String, port: Int?, origin: String) {
    #expect(SiteStore.origin(scheme: scheme, host: host, port: port) == origin)
  }

  @Test func refusesHostsThatAreNotHosts() {
    #expect(SiteStore.normalize("a/b") == "")
    #expect(SiteStore.normalize(String(repeating: "a", count: 300)) == "")
    #expect(SiteStore.normalize(" www.Example.org. ") == "example.org")
  }
}
