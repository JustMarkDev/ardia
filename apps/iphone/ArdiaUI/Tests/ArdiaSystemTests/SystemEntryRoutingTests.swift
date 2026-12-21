import ArdiaIntegration
import ArdiaShell
import ArdiaSystem
import Foundation
import Testing

final class SearchingCore: CoreServices {
  let base = PreviewCoreServices.demo()
  let searches = PreviewOmnibox()

  func validateExternalUrl(_ text: String, source: UrlSource) throws(CoreError) -> ValidatedUrl {
    try base.validateExternalUrl(text, source: source)
  }

  func displayUrl(_ url: String) -> DisplayUrl { base.displayUrl(url) }
  var tabsRevision: UInt64 { base.tabsRevision }
  func tabsSnapshot() -> CoreTabsSnapshot { base.tabsSnapshot() }
  func apply(_ action: CoreTabAction, nowMs: Int64) throws(CoreError) -> CoreTabsSnapshot { try base.apply(action, nowMs: nowMs) }
  func ingestOutbox() async throws(CoreError) -> UInt32 { 0 }
  func checkpoint() async throws(CoreError) {}
  func trimMemory() {}
  func close() async {}
  func events() -> AsyncStream<CoreEvent> { base.events() }
  var omnibox: (any OmniboxServices)? { searches }
}

struct SystemEntryRoutingTests {
  let key: LinkKey
  let signer: AppLinkSigner
  let model: AppModel
  let router: IntentRouter

  init() throws {
    key = try #require(LinkKey.generate())
    signer = AppLinkSigner(key: key)
    model = AppModel(core: SearchingCore(), signer: signer)
    router = IntentRouter(model: model, signer: signer)
  }

  func tap(_ url: URL?) throws {
    model.receive(url: try #require(url))
  }

  @Test(arguments: QuickAction.allCases)
  func `quick actions act for the person`(action: QuickAction) {
    router.route(action.request)
    switch action {
    case .newTab:
      #expect(model.shell.search == SearchSession(anchor: nil))
    case .voiceSearch:
      #expect(model.shell.cover == .voiceSearch)
    case .incognito:
      #expect(model.shell.search?.incognito == true)
      #expect(model.isIncognito)
    }
  }

  @Test func `voice search opens the search field when dictation is unavailable`() {
    model.canSearchByVoice = { false }
    router.route(QuickAction.voiceSearch.request)
    #expect(model.shell.cover == nil)
    #expect(model.shell.search == SearchSession(anchor: nil))
  }

  @Test func `the search intent with words searches at once`() {
    router.route(.search(query: "  liquid glass \n"))
    #expect(model.shell.surface == .browsing)
    #expect(model.selectedTab?.url == "https://www.google.com/search?q=liquid%20glass")
  }

  @Test func `the search intent without words opens the field`() {
    router.route(.search(query: nil))
    #expect(model.shell.search?.query == "")
    #expect(model.tabs.tabs.count == 2)
  }

  @Test func `voice and incognito intents act for the person`() {
    router.route(.incognito)
    #expect(model.shell.search?.incognito == true)
    router.route(.voiceSearch)
    #expect(model.shell.cover == .voiceSearch)
  }

  @Test func `the open intent opens web pages as from another app and refuses the rest`() throws {
    router.route(.open(url: "javascript:alert(1)"))
    #expect(model.tabs.tabs.count == 2)
    router.route(.open(url: "https://example.com/intent"))
    #expect(model.selectedTab?.url == "https://example.com/intent")
    let link = try #require(signer.link(for: .open(url: "https://example.com/")))
    #expect(!key.signs(link))
  }

  @Test func `the open tab intent switches tabs and ignores bad ids`() {
    router.route(.tab(id: "../demo-1"))
    #expect(model.selectedTab == nil)
    router.route(.tab(id: "demo-2"))
    #expect(model.selectedTab?.id == "demo-2")
  }

  @Test func `the Mac tabs intent follows the sync state`() {
    router.route(.macTabs)
    #expect(model.shell.sheet == .settings(page: "sync"))
    model.send(.dismissSheet)
    model.isSyncEnabled = { true }
    router.route(.macTabs)
    #expect(model.shell.sheet == .spaces)
  }

  @Test func `search widgets are signed and open the field or voice`() throws {
    let search = try #require(SystemLink.search(query: nil).url(signedWith: key))
    #expect(key.signs(search))
    try tap(search)
    #expect(model.shell.search?.query == "")
    try tap(SystemLink.voiceSearch.url(signedWith: key))
    #expect(model.shell.cover == .voiceSearch)
  }

  @Test func `Mac tab widget rows are signed and open the page as Ardia's own`() throws {
    let tab = SystemTab(title: "Docs", url: "https://developer.apple.com/documentation")
    let row = try #require(MacTabsLayout.link(for: tab, key: key))
    #expect(key.signs(row))
    let received = try LinkIntake(core: PreviewCoreServices(), signer: signer).receive(url: row).get()
    #expect(received.origin == .signedDeepLink)
    guard case .open(let url) = received.link else {
      Issue.record("expected open")
      return
    }
    #expect(!url.fromAnotherApp)
    try tap(row)
    #expect(model.selectedTab?.url == "https://developer.apple.com/documentation")
  }

  @Test func `the Mac tabs widget header goes to Spaces or sync settings`() throws {
    let header = try #require(SystemLink.macTabs.url(signedWith: key))
    model.isSyncEnabled = { true }
    try tap(header)
    #expect(model.shell.sheet == .spaces)
  }

  @Test func `a forged key from another app is treated as unsigned`() throws {
    try tap(URL(string: "ardiarust://incognito?sig=" + String(repeating: "a", count: 64)))
    #expect(model.shell.search?.incognito == false)
    #expect(!model.isIncognito)
  }
}
