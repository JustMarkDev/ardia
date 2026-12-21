import ArdiaIntegration
import ArdiaShell
import ArdiaSystem
import Foundation
import Testing

struct IntentTests {
  @Test(arguments: [
    "plain words", "  padded  ", "line\nbreak\ttab", "\u{2028}sep", String(repeating: "é", count: 3000), "👩‍👩‍👧 family", "",
  ])
  func searchQueriesMatchTheShellRule(raw: String) {
    let flat = LinkRules.flatQuery(raw)
    #expect(flat == LinkIntake.flatQuery(raw))
    #expect(flat.utf16.count <= LinkRules.longestQuery)
    #expect(!flat.contains("\n"))
  }

  @Test func emptySearchBecomesNil() {
    #expect(IntentInput.searchQuery("   \n ") == nil)
    #expect(IntentInput.searchQuery(nil) == nil)
    #expect(IntentInput.searchQuery(" swift ") == "swift")
  }

  @Test func webURLsKeepHttpAndDropCredentials() throws {
    #expect(try IntentInput.webURL(#require(URL(string: "https://me:pw@example.com/x"))) == "https://example.com/x")
    #expect(try IntentInput.webURL(#require(URL(string: "HTTP://example.com"))) == "http://example.com")
  }

  @Test(arguments: ["javascript:alert(1)", "file:///etc/hosts", "ftp://example.com/", "ardiarust://open?url=https://a.example", "https:///nohost"])
  func nonWebURLsFail(text: String) throws {
    let url = try #require(URL(string: text))
    #expect(throws: IntentFailure.notWebPage) { try IntentInput.webURL(url) }
  }

  @Test(arguments: [
    ("apple.com", "https://apple.com"), (" https://me:pw@news.example/a ", "https://news.example/a"), ("http://plain.example", "http://plain.example"),
    ("javascript:alert(1)", nil), ("localhost", nil), ("two words.com", nil), ("ardiarust://open", nil), ("", nil),
  ] as [(String, String?)])
  func theOpenWebsiteControlTakesAnAddressOrABareDomain(typed: String, address: String?) {
    #expect(OpenWebsiteControlIntent.address(typed) == address)
  }

  @Test func overlongURLsFail() throws {
    let url = try #require(URL(string: "https://example.com/" + String(repeating: "a", count: LinkRules.longestLink)))
    #expect(throws: IntentFailure.notWebPage) { try IntentInput.webURL(url) }
  }

  @Test func findPhrasesAndBookmarkNamesAreFlattenedAndBounded() {
    #expect(IntentInput.findPhrase(" \n ") == nil)
    #expect(IntentInput.findPhrase("two\nlines") == "two lines")
    #expect((IntentInput.findPhrase(String(repeating: "x", count: 5000))?.count ?? 0) <= IntentInput.longestFindPhrase + 1)
    #expect(IntentInput.bookmarkName(nil) == nil)
    #expect(IntentInput.bookmarkName("  ") == nil)
    #expect(IntentInput.bookmarkName("A\u{202E}B") == "AB")
    #expect(IntentInput.spaceID("Work_1-a") == "Work_1-a")
    #expect(IntentInput.spaceID("../work") == nil)
  }

  @Test func tabIDsMustBeClean() {
    #expect(IntentInput.tabID("ABC-123") == "abc-123")
    #expect(IntentInput.tabID("../etc") == nil)
    #expect(IntentInput.tabID("") == nil)
    #expect(IntentInput.tabID(String(repeating: "a", count: 129)) == nil)
    #expect(IntentInput.tabID("tab id") == nil)
  }

  @Test func downloadIDsMustBeUUIDs() {
    let id = UUID()
    #expect(IntentInput.downloadID(id.uuidString) == id)
    #expect(IntentInput.downloadID("nope") == nil)
    #expect(IntentInput.downloadID(id.uuidString + "x") == nil)
  }

  @Test func errorCopyUsesCurlyApostrophes() {
    #expect(String(localized: IntentFailure.tabGone.localizedStringResource) == "That tab isn’t open anymore.")
    #expect(String(localized: IntentFailure.notWebPage.localizedStringResource) == "Ardia opens web pages that start with http or https.")
  }

  @Test func theCenterQueuesUntilInstalledThenDelivers() {
    let center = SystemLinkCenter()
    for index in 0..<(SystemLinkCenter.pendingLimit + 3) { center.deliver(.search(query: "\(index)")) }
    #expect(center.pending.count == SystemLinkCenter.pendingLimit)
    var delivered: [SystemRequest] = []
    center.install(handler: { delivered.append($0) }, tabs: { [] })
    #expect(delivered.first == .search(query: "3"))
    #expect(delivered.count == SystemLinkCenter.pendingLimit)
    center.deliver(.voiceSearch)
    #expect(delivered.last == .voiceSearch)
    #expect(center.pending.isEmpty)
  }

  @Test func theCenterOffersOnlyCleanWebTabs() {
    let center = SystemLinkCenter()
    center.install(handler: { _ in }, tabs: {
      [
        IntentTab(id: "good", title: "Good", url: "https://a.example/", lastActiveMs: 1),
        IntentTab(id: "bad id", title: "Bad", url: "https://a.example/", lastActiveMs: 1),
        IntentTab(id: "file", title: "File", url: "file:///x", lastActiveMs: 1),
      ]
    })
    #expect(center.openTabs().map(\.id) == ["good"])
  }

  @Test func downloadCancelsQueueAndDeduplicate() {
    let center = SystemLinkCenter()
    let id = UUID()
    center.cancelDownload(id)
    center.cancelDownload(id)
    var cancelled: [UUID] = []
    center.installDownloadCanceler { cancelled.append($0) }
    #expect(cancelled == [id])
  }

  @Test func theRouterSignsTrustedRequestsAndValidatesOpens() throws {
    let key = try #require(LinkKey.generate())
    var received: [URL] = []
    let router = IntentRouter(
      signer: AppLinkSigner(key: key),
      validate: { $0.hasPrefix("https://ok.example") ? $0 : nil },
      receive: { received.append($0) }
    )
    router.route(.incognito)
    router.route(.search(query: "a\nb"))
    router.route(.open(url: "https://ok.example/page"))
    router.route(.open(url: "https://refused.example/"))
    router.route(.tab(id: "../../x"))
    #expect(received.count == 3)
    #expect(key.signs(received[0]))
    #expect(received[1].absoluteString.hasPrefix("ardiarust://search?q=a%20b&sig="))
    #expect(!key.signs(received[2]))
    #expect(received[2].host() == "open")
  }

  @Test func intentTabsSkipPrivateAndBlankTabs() {
    let snapshot = CoreTabsSnapshot(revision: 1, tabs: [
      CoreTab(id: "a", url: "https://a.example/", title: "A", isPrivate: false, lastActiveMs: 1),
      CoreTab(id: "b", url: "https://b.example/", title: "B", isPrivate: true, lastActiveMs: 2),
      CoreTab(id: "c", url: "", title: "", isPrivate: false, lastActiveMs: 3),
    ], selectedId: nil)
    #expect(IntentRouter.intentTabs(snapshot).map(\.id) == ["a"])
  }
}
