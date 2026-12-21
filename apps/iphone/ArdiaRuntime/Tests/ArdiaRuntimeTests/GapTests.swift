import ArdiaCoreKit
import ArdiaSettings
import ArdiaShell
import ArdiaWeb
import Foundation
import Synchronization
import Testing
import WebKit
@testable import ArdiaRuntime

nonisolated final class ListServer: Sendable {
  let answers: [String: Result<Data, URLError>]
  let calls = Mutex(0)

  init(answers: [String: Result<Data, URLError>]) {
    self.answers = answers
  }

  func fetch(_ url: URL) throws -> Data {
    calls.withLock { $0 += 1 }
    guard let answer = answers[url.absoluteString] else { throw URLError(.cannotFindHost) }
    return try answer.get()
  }
}

@Suite("Custom filter lists on disk", .timeLimit(.minutes(1)))
struct CustomFilterListsTests {
  let scratch: Scratch
  let defaults: UserDefaults
  let suite = "ardia.tests.lists.\(UUID().uuidString)"

  init() throws {
    scratch = try Scratch()
    defaults = try #require(UserDefaults(suiteName: suite))
  }

  func lists(_ server: ListServer) -> CustomFilterLists {
    CustomFilterLists(directory: scratch.root.appending(path: "Lists"), defaults: defaults) { try server.fetch($0) }
  }

  @Test("Adding a list downloads, validates, saves and survives a relaunch")
  func addsAndReloads() async throws {
    let server = ListServer(answers: ["https://lists.example.com/a.txt": .success(Data("! Title: Example List\n||ads.example^\n".utf8))])
    let store = lists(server)
    let added = try await store.add("https://lists.example.com/a.txt", known: []).get()
    #expect(store.entries.map(\.title) == ["Example List"])
    #expect(store.ruleTexts[added]?.contains("||ads.example^") == true)
    let reopened = lists(server)
    #expect(reopened.ids == [added])
    await reopened.load()
    #expect(reopened.ruleTexts[added]?.contains("||ads.example^") == true)
    reopened.remove(added)
    #expect(lists(server).ids.isEmpty)
    defaults.removePersistentDomain(forName: suite)
    scratch.remove()
  }

  @Test("Refusals: http, duplicates, web pages, oversize, network errors")
  func refusals() async throws {
    let html = Data("<!doctype html><html>Not found</html>".utf8)
    let server = ListServer(answers: [
      "https://lists.example.com/page": .success(html),
      "https://lists.example.com/big": .success(Data(count: CustomFilterList.largestText + 1)),
      "https://lists.example.com/offline": .failure(URLError(.notConnectedToInternet)),
      "https://lists.example.com/ok": .success(Data("||a.example^".utf8)),
    ])
    let store = lists(server)
    #expect(await store.add("http://lists.example.com/ok", known: []) == .failure(.invalidAddress))
    #expect(server.calls.withLock { $0 } == 0)
    #expect(await store.add("https://lists.example.com/page", known: []) == .failure(.notAFilterList))
    #expect(await store.add("https://lists.example.com/big", known: []) == .failure(.tooLarge))
    #expect(await store.add("https://lists.example.com/offline", known: []) == .failure(.offline))
    let id = try await store.add("https://lists.example.com/ok", known: []).get()
    #expect(await store.add("https://lists.example.com/ok", known: []) == .failure(.alreadyAdded))
    #expect(await store.add("https://lists.example.com/ok", known: [id]) == .failure(.alreadyAdded))
    #expect(store.ids == [id])
    defaults.removePersistentDomain(forName: suite)
    scratch.remove()
  }

  @Test("Refresh keeps the old text and records a failure when a list goes away")
  func refreshFailureKeepsText() async throws {
    let good = ListServer(answers: ["https://lists.example.com/ok": .success(Data("||a.example^".utf8))])
    let id = try await lists(good).add("https://lists.example.com/ok", known: []).get()
    let gone = lists(ListServer(answers: [:]))
    await gone.refresh()
    #expect(gone.ruleTexts[id] == "||a.example^")
    #expect(gone.failures[id] == .cannotFindHost)
    defaults.removePersistentDomain(forName: suite)
    scratch.remove()
  }

  @Test("Tampered stored entries are dropped")
  func tamperedEntries() throws {
    let entries = [CustomListEntry(id: "custom-000000000000", url: try #require(URL(string: "https://a.example/x")), title: "x")]
    defaults.set(try JSONEncoder().encode(entries), forKey: CustomFilterLists.defaultsKey)
    #expect(lists(ListServer(answers: [:])).ids.isEmpty)
    defaults.removePersistentDomain(forName: suite)
    scratch.remove()
  }
}

@Suite("Page menu gaps over the real core", .timeLimit(.minutes(1)))
struct PageMenuGapTests {
  @Test("Trusted sites switch blockers off for the host and its subdomains")
  func trustedSites() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let source = LiveContentRuleSource(runtime: runtime, bundledDirectory: nil, lists: { [] }, exemptHosts: { ["example.com"] })
    #expect(!source.blockersEnabled(forHost: "example.com", isPrivate: false))
    #expect(!source.blockersEnabled(forHost: "www.news.example.com", isPrivate: false))
    #expect(source.blockersEnabled(forHost: "notexample.com", isPrivate: false))
    #expect(source.blockersEnabled(forHost: nil, isPrivate: false))
    #expect(await source.ruleLists(isPrivate: false).isEmpty)
    await runtime.close()
  }

  @Test("My Filters and selected lists reach the rule compiler")
  func myFiltersCompile() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let lists = [CoreFilterList(id: LiveContentRuleSource.myFiltersId, source: .filters(text: "||ads.example^\n"))]
    let source = LiveContentRuleSource(runtime: runtime, bundledDirectory: nil, lists: { lists }, exemptHosts: { [] })
    let specs = await source.ruleLists(isPrivate: false)
    #expect(!specs.isEmpty)
    #expect((source.ruleCount(for: LiveContentRuleSource.myFiltersId) ?? 0) > 0)
    await runtime.close()
  }

  @Test("Cold launch rule preparation loads persisted blocking flags and custom lists before settings.start")
  func coldLaunchPrepareRuleInputs() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(await runtime.openedClient())
    try client.settings.set(key: .blockingAds, value: .bool(false))
    try client.settings.set(key: .blockingTrackers, value: .bool(false))
    try client.settings.set(key: .blockingCookieBanners, value: .bool(false))

    let customDir = scratch.root.appending(path: "custom-lists", directoryHint: .isDirectory)
    let suiteName = "cold-launch-\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }
    let listURL = try #require(URL(string: "https://lists.example.test/custom.txt"))
    let listId = CustomFilterList.id(for: listURL)
    let entry = CustomListEntry(id: listId, url: listURL, title: "Custom")
    defaults.set(try JSONEncoder().encode([entry]), forKey: CustomFilterLists.defaultsKey)
    #expect(await CustomFilterLists.write("||custom-ad.example^\n", id: listId, directory: customDir))
    try client.settings.set(key: .filterSelection, value: SettingsBridge.hostsValue([listId]))

    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "Test")
    let vault = LiveLoginVault(sync: sync, currentSpace: { nil })
    let customLists = CustomFilterLists(directory: customDir, defaults: defaults)
    let settings = LiveSettings(
      runtime: runtime,
      sync: sync,
      vault: vault,
      bundledLists: [],
      offers: SettingsOffers(pinchToSummarize: false, defaultBrowser: false, isDefaultBrowser: false),
      customLists: customLists
    )
    let source = LiveContentRuleSource(
      runtime: runtime,
      bundledDirectory: nil,
      lists: { await settings.prepareRuleInputs() },
      exemptHosts: { settings.trustedHosts }
    )
    let specs = await source.ruleLists(isPrivate: false)
    #expect(!specs.isEmpty)
    #expect((source.ruleCount(for: listId) ?? 0) > 0)
    #expect(source.ruleCount(for: BuiltInBlockRules.adsId) == nil)
    await runtime.close()
  }

  @Test("Recent searches come from history, newest first, and forgetting removes every visit")
  func recentSearches() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let now = Date().unixMilliseconds
    let tabId = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: now).selectedId)
    let urls = [
      "https://www.google.com/search?q=sintra", "https://example.com/", "https://duckduckgo.com/?q=tides", "https://www.bing.com/search?q=Sintra",
    ]
    for (index, url) in urls.enumerated() {
      _ = try await runtime.commitNavigation(
        CoreNavigationCommit(
          tabId: tabId, navigationId: UInt64(index + 1), url: url, title: url, faviconUrl: nil, transition: .link, canGoBack: index > 0,
          canGoForward: false, committedMs: now + Int64(index) * 1000))
    }
    let omnibox = LiveOmnibox(runtime: runtime)
    #expect(await omnibox.idle(limit: 8).recentSearches == ["Sintra", "tides"])
    try await omnibox.forgetSearch("sintra")
    #expect(await omnibox.idle(limit: 8).recentSearches == ["tides"])
    await runtime.close()
  }

  @Test("Pinned links match across tiles, folders and nested groups")
  func pinnedURLs() {
    let tab = { (url: String) in ViewPinnedTab(key: url, title: url, url: url, icon: nil) }
    let pinned = ViewPinned(
      tiles: [ViewPinnedTile(tab: tab("https://tile.example/"), folder: [tab("https://Folder.example/a#x")])],
      sections: [.group(ViewPinnedGroup(key: "g", name: "G", icon: nil, color: nil, items: [.tab(tab("https://deep.example/b"))]))])
    #expect(PinnedURLs.contains("https://tile.example", in: pinned))
    #expect(PinnedURLs.contains("https://folder.example/a", in: pinned))
    #expect(PinnedURLs.contains("https://deep.example/b", in: pinned))
    #expect(!PinnedURLs.contains("https://other.example/", in: pinned))
  }

  @Test("Translation remembers the language and the first confirmation")
  func translationPreferences() throws {
    let suite = "ardia.tests.translate.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    let preferences = TranslationPreferences(runtime: nil, defaults: defaults)
    #expect(!preferences.confirmed)
    preferences.confirm()
    preferences.remember("fr")
    preferences.remember("<script>")
    let reopened = TranslationPreferences(runtime: nil, defaults: defaults)
    #expect(reopened.confirmed)
    #expect(reopened.target == "fr")
    defaults.removePersistentDomain(forName: suite)
  }

  @Test("Night Shade resolves per site over the global mode and installs once")
  func nightShade() throws {
    let suite = "ardia.tests.shade.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    let sites = SiteStore(defaults: defaults)
    var global = SiteNightShade.automatic
    let webView = WKWebView(frame: .zero, configuration: WKWebViewConfiguration())
    let controller = NightShadeController(sites: sites, globalMode: { global }, webViews: { [(webView, false)] }, defaults: defaults)
    #expect(controller.isOn(for: "a.example", isPrivate: false, dark: true))
    #expect(!controller.isOn(for: "a.example", isPrivate: false, dark: false))
    controller.setSite(false, host: "a.example", isPrivate: false)
    #expect(!controller.isOn(for: "a.example", isPrivate: false, dark: true))
    global = .always
    #expect(controller.isOn(for: "b.example", isPrivate: false, dark: false))
    controller.recordTone(host: "www.dark.example", isPrivate: false, dark: true)
    #expect(controller.knownDark(for: "dark.example", isPrivate: false))
    controller.recordTone(host: "secret.example", isPrivate: true, dark: true)
    #expect(controller.knownDark(for: "secret.example", isPrivate: true))
    #expect(!controller.knownDark(for: "secret.example", isPrivate: false))
    controller.endPrivateBrowsing()
    #expect(!controller.knownDark(for: "secret.example", isPrivate: true))
    let reopened = NightShadeController(sites: sites, globalMode: { global }, webViews: { [] }, defaults: defaults)
    #expect(reopened.knownDark(for: "dark.example", isPrivate: false))
    controller.installAll()
    controller.installAll()
    let scripts = webView.configuration.userContentController.userScripts.filter { $0.source.contains("__ardiaNightShade") }
    #expect(scripts.count == 1)
    #expect(NightShadeScript.source(nil).contains("invert(0.87)"))
    #expect(NightShadeScript.source(nil).contains("if (wanted() && !knownDark)"))
    #expect(NightShadeScript.apply(.always) == "window.__ardiaNightShade && window.__ardiaNightShade(\"always\")")
    defaults.removePersistentDomain(forName: suite)
  }

  @Test("Blocking category toggles filter bundled lists and fall back to built-in rules")
  func blockingCategoryToggles() {
    let bundled = ["easylist", "easyprivacy", "annoyances-cookies"]
    let allSelected = Set(bundled)
    let all = BuiltInBlockRules.inputs(
      bundled: bundled, selected: allSelected, adsEnabled: true, trackersEnabled: true, cookieBannersEnabled: true
    )
    #expect(all.map(\.id) == bundled)

    let noCookies = BuiltInBlockRules.inputs(
      bundled: bundled, selected: allSelected, adsEnabled: true, trackersEnabled: true, cookieBannersEnabled: false
    )
    #expect(noCookies.map(\.id) == ["easylist", "easyprivacy"])

    let onlyCookies = BuiltInBlockRules.inputs(
      bundled: bundled, selected: allSelected, adsEnabled: false, trackersEnabled: false, cookieBannersEnabled: true
    )
    #expect(onlyCookies.map(\.id) == ["annoyances-cookies"])

    let fallback = BuiltInBlockRules.inputs(
      bundled: [], selected: [], adsEnabled: true, trackersEnabled: false, cookieBannersEnabled: true
    )
    #expect(fallback.map(\.id) == [BuiltInBlockRules.adsId, BuiltInBlockRules.cookieBannersId])

    let allOff = BuiltInBlockRules.inputs(
      bundled: [], selected: [], adsEnabled: false, trackersEnabled: false, cookieBannersEnabled: false
    )
    #expect(allOff.isEmpty)
  }
}
