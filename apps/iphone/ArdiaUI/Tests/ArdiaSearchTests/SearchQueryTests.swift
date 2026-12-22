import ArdiaDesign
import ArdiaShell
import CoreGraphics
import Foundation
import Testing
@testable import ArdiaSearch

struct SearchQueryTests {
  let sleeper = ManualSleeper()

  func makeQuery(
    omnibox: FakeOmnibox = FakeOmnibox(),
    fetcher: FakeFetcher = FakeFetcher(),
    pasteboard: FakePasteboard = FakePasteboard(offer: nil, content: nil),
    context: SearchContext = SearchContext(),
    incognito: Bool = false
  ) -> SearchQuery {
    let sleeper = sleeper
    return SearchQuery(
      core: PreviewCoreServices(),
      omnibox: omnibox,
      fetcher: fetcher,
      pasteboard: pasteboard,
      context: context,
      incognito: incognito,
      sleep: { try await sleeper.sleep($0) },
      nowMs: { 1_000 }
    )
  }

  @Test func `typing quickly asks the core once, for the last text`() async {
    let omnibox = FakeOmnibox(remote: false)
    let query = makeQuery(omnibox: omnibox)
    query.update("s")
    query.update("sw")
    query.update("swi")
    await settle { sleeper.pending == 1 }
    #expect(omnibox.calls.isEmpty)
    sleeper.advance()
    await settle { !query.rows.isEmpty }
    #expect(omnibox.calls.map(\.query) == ["swi"])
    #expect(query.rows.first?.queryText == "swi")
    #expect(sleeper.durations.allSatisfy { $0 == SearchTiming.localDebounce })
  }

  @Test func `a warm local hit fills rows and completion on the keystroke without the debounce`() {
    let omnibox = FakeOmnibox(remote: false, warm: true, completion: { $0 == "git" ? "hub.com" : "" })
    let query = makeQuery(omnibox: omnibox)
    query.update("git")
    #expect(query.rows.map(\.queryText) == ["git"])
    #expect(query.completion == "hub.com")
    #expect(omnibox.warmCalls.map(\.query) == ["git"])
    #expect(omnibox.calls.isEmpty)
    #expect(sleeper.durations.isEmpty)
    #expect(query.publishedGenerations.count == 1)
  }

  @Test func `settings keep Browse for Me and the highest ranked suggestions in a full list`() {
    var items = (0..<SearchTiming.typedLimit).map {
      OmniboxSuggestion.page(key: "page\($0)", url: "https://example.com/\($0)", title: "", favicon: nil, tabId: nil)
    }
    let settings = ["searchEngine", "search"].map {
      SettingsSearchResult(page: $0, title: $0, path: nil, systemImage: "gear")
    }
    func ids() -> [String] { SearchQuery.typedRows(items, browseForMe: "search", settings: settings).map(\.id) }
    #expect(ids() == ["page0", "settings:searchEngine", "settings:search", "page1", "page2", "page3", "page4", "page5", "browseForMe"])
    items[0] = .search(key: "query", query: "search", url: "", engine: "Example", suggested: false, bang: false)
    #expect(ids() == ["query", "settings:searchEngine", "settings:search", "browseForMe", "page1", "page2", "page3", "page4", "page5"])
  }

  @Test func `a warm hit on delete never completes inline`() {
    let omnibox = FakeOmnibox(remote: false, warm: true, completion: { _ in "hub.com" })
    let query = makeQuery(omnibox: omnibox)
    query.update("git")
    query.update("gi", isDeletion: true)
    #expect(query.completion.isEmpty)
    #expect(omnibox.warmCalls.last?.options.preventInline == true)
    #expect(sleeper.durations.isEmpty)
  }

  @Test func `a cold miss falls back to the debounced core query`() async {
    let omnibox = FakeOmnibox(remote: false, warm: false)
    let query = makeQuery(omnibox: omnibox)
    query.update("swi")
    #expect(omnibox.warmCalls.map(\.query) == ["swi"])
    #expect(query.rows.isEmpty)
    await settle { sleeper.pending == 1 }
    #expect(sleeper.durations == [SearchTiming.localDebounce])
    sleeper.advance()
    await settle { !query.rows.isEmpty }
    #expect(omnibox.calls.map(\.query) == ["swi"])
  }

  @Test func `a warm hit still waits the remote debounce before fetching`() async {
    let omnibox = FakeOmnibox(remote: true, warm: true)
    let fetcher = FakeFetcher()
    let query = makeQuery(omnibox: omnibox, fetcher: fetcher)
    query.update("swift")
    #expect(query.rows.compactMap(\.queryText) == ["swift"])
    await settle { sleeper.pending == 1 }
    #expect(sleeper.durations == [SearchTiming.remoteDebounce])
    #expect(fetcher.requests.isEmpty)
    sleeper.advance()
    await settle { query.rows.count == 3 }
    #expect(query.rows.compactMap(\.queryText) == ["swift", "alpha", "beta"])
    #expect(fetcher.requests.count == 1)
  }

  @Test(arguments: [200, 429]) func `the core hears how the search engine answered`(status: Int) async {
    let omnibox = FakeOmnibox(remote: true, warm: true)
    let query = makeQuery(omnibox: omnibox, fetcher: FakeFetcher(status: status))
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !omnibox.answered.isEmpty }
    #expect(omnibox.answered == [status])
  }

  @Test func `typing over a warm hit cancels its pending remote fetch`() async {
    let omnibox = FakeOmnibox(remote: true, warm: true)
    let fetcher = FakeFetcher()
    let query = makeQuery(omnibox: omnibox, fetcher: fetcher)
    query.update("swif")
    await settle { sleeper.pending == 1 }
    query.update("swift")
    #expect(query.rows.compactMap(\.queryText) == ["swift"])
    await settle { sleeper.pending == 1 && sleeper.durations.count == 2 }
    sleeper.advance()
    await settle { query.rows.count == 3 }
    #expect(fetcher.requests.count == 1)
    #expect(fetcher.requests.first?.0.absoluteString.hasSuffix("swift") == true)
  }

  @Test func `new text cancels the suggestion still running in the core`() async {
    let omnibox = FakeOmnibox(remote: false)
    omnibox.hold("swi")
    let query = makeQuery(omnibox: omnibox)
    query.update("swi")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { omnibox.calls.count == 1 }
    query.update("swif")
    await settle { omnibox.cancelled == ["swi"] }
    #expect(omnibox.cancelled == ["swi"])
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { query.rows.first?.queryText == "swif" }
    #expect(query.rows.map(\.queryText) == ["swif"])
  }

  @Test func `a late answer for older text never replaces newer rows`() async {
    let omnibox = FakeOmnibox(remote: false, ignoresCancellation: true)
    omnibox.hold("old")
    let query = makeQuery(omnibox: omnibox)
    query.update("old")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { omnibox.calls.count == 1 }
    query.update("new")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { query.rows.first?.queryText == "new" }
    omnibox.release("old")
    for _ in 0..<200 { await Task.yield() }
    #expect(query.rows.map(\.queryText) == ["new"])
    #expect(query.publishedGenerations.count == 1)
  }

  @Test func `remote suggestions arrive after local rows and are size capped`() async throws {
    let omnibox = FakeOmnibox(remote: true)
    let fetcher = FakeFetcher()
    let query = makeQuery(omnibox: omnibox, fetcher: fetcher)
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !query.rows.isEmpty && sleeper.pending == 1 }
    #expect(query.rows.count == 1)
    #expect(fetcher.requests.isEmpty)
    sleeper.advance()
    await settle { query.rows.count == 3 }
    let request = try #require(fetcher.requests.first)
    #expect(request.1 == SearchTiming.longestRemoteBody)
    #expect(query.rows.compactMap(\.queryText) == ["swift", "alpha", "beta"])
    #expect(sleeper.durations == [SearchTiming.localDebounce, SearchTiming.remoteDebounce])
  }

  @Test func `an oversized remote reply is dropped and local rows stay`() async {
    let fetcher = FakeFetcher(body: Data(repeating: 0x61, count: SearchTiming.longestRemoteBody + 1))
    let query = makeQuery(omnibox: FakeOmnibox(remote: true), fetcher: fetcher)
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { fetcher.requests.count == 1 }
    for _ in 0..<100 { await Task.yield() }
    #expect(query.rows.compactMap(\.queryText) == ["swift"])
  }

  @Test func `incognito never fetches remote suggestions`() async {
    let fetcher = FakeFetcher()
    let omnibox = FakeOmnibox(remote: true)
    let query = makeQuery(omnibox: omnibox, fetcher: fetcher, incognito: true)
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !query.rows.isEmpty }
    for _ in 0..<100 { await Task.yield() }
    #expect(sleeper.pending == 0)
    #expect(fetcher.requests.isEmpty)
    #expect(query.remoteFetches == 0)
  }

  @Test func `switching to incognito while a remote fetch waits drops it`() async {
    let fetcher = FakeFetcher()
    let query = makeQuery(omnibox: FakeOmnibox(remote: true), fetcher: fetcher)
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !query.rows.isEmpty && sleeper.pending == 1 }
    query.setIncognito(true)
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { sleeper.pending == 0 }
    for _ in 0..<100 { await Task.yield() }
    #expect(fetcher.requests.isEmpty)
  }

  @Test func `private addresses and remote-off settings skip the network`() async {
    let fetcher = FakeFetcher()
    let off = makeQuery(omnibox: FakeOmnibox(remote: false), fetcher: fetcher)
    off.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !off.rows.isEmpty }
    let address = makeQuery(omnibox: FakeOmnibox(remote: true), fetcher: fetcher)
    address.update("localhost:3000")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !address.rows.isEmpty }
    for _ in 0..<100 { await Task.yield() }
    #expect(sleeper.pending == 0)
    #expect(fetcher.requests.isEmpty)
  }

  @Test func `a public address asks for suggestions like the React app`() async throws {
    let fetcher = FakeFetcher()
    let query = makeQuery(omnibox: FakeOmnibox(remote: true), fetcher: fetcher)
    query.update("example.com")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !query.rows.isEmpty && sleeper.pending == 1 }
    sleeper.advance()
    await settle { fetcher.requests.count == 1 }
    let request = try #require(fetcher.requests.first)
    #expect(request.0.absoluteString == "https://suggest.example/?q=example%2Ecom")
  }

  @Test(arguments: [
    "localhost:3000", "http://example.com", "https://example.com/", "user@example.com", "192.168.1.1", "10.0.0.1/admin",
    "printer.local", "router.lan", "build.internal", "example.com/reset?token=1", "example.com#secret", "example.com/a=b",
    "intranet", "[::1]", "example..com",
  ])
  func `private or secret-bearing addresses never leave the device`(text: String) {
    #expect(SearchInput.suggestable(text, isAddress: true) == nil)
  }

  @Test func `suggestion text keeps public addresses and plain searches and drops bangs`() {
    #expect(SearchInput.suggestable("example.com", isAddress: true) == "example.com")
    #expect(SearchInput.suggestable("github.com/apple/swift", isAddress: true) == "github.com/apple/swift")
    #expect(SearchInput.suggestable("  swift tutorials ", isAddress: false) == "swift tutorials")
    #expect(SearchInput.suggestable("? example.com", isAddress: false) == "example.com")
    #expect(SearchInput.suggestable("!w swift", isAddress: false) == nil)
    #expect(SearchInput.suggestable("swift !w", isAddress: false) == nil)
    #expect(SearchInput.suggestable("javascript:alert(1)", isAddress: false) == nil)
    #expect(SearchInput.suggestable(String(repeating: "a", count: SearchInput.longestSuggestQuery + 1), isAddress: false) == nil)
  }

  @Test func `incognito idle hides remembered searches and Mac tabs and shows the caption`() async {
    let idle = OmniboxIdle(
      recentSearches: ["swift"],
      macTabs: [OmniboxMacTab(url: "https://swift.org/", title: "Swift", device: "Mac")]
    )
    let regular = makeQuery(omnibox: FakeOmnibox(idle: idle))
    await regular.start()
    #expect(regular.rows.count == 2)
    #expect(!regular.showsIncognitoCaption)
    let incognito = makeQuery(omnibox: FakeOmnibox(idle: idle), incognito: true)
    await incognito.start()
    #expect(incognito.rows.isEmpty)
    #expect(incognito.showsIncognitoCaption)
  }

  @Test func `idle rows stop at five with the current page lowest`() async {
    let idle = OmniboxIdle(recentSearches: (1...8).map { "search \($0)" })
    let query = makeQuery(
      omnibox: FakeOmnibox(idle: idle),
      pasteboard: FakePasteboard(offer: .link, content: "https://example.com"),
      context: SearchContext(currentPage: .init(url: "https://ardia.dev/", title: "Ardia", tabID: "t1"))
    )
    await query.start()
    #expect(query.rows.count == 6)
    #expect(query.rows.first?.id == "currentPage")
    #expect(query.rows[1].kind == .paste(.link))
    #expect(!query.showsPins)
  }

  @Test func `opening search detects a copied link without reading it`() async {
    let pasteboard = FakePasteboard(offer: .link, content: "https://example.com/page")
    let query = makeQuery(pasteboard: pasteboard)
    await query.start()
    #expect(pasteboard.detections == 1)
    #expect(pasteboard.reads == 0)
    #expect(query.rows.first?.kind == .paste(.link))
    query.update("a")
    #expect(!query.rows.contains { $0.kind == .paste(.link) })
  }

  @Test func `tapping Paste and Go reads once and opens the link`() async throws {
    let pasteboard = FakePasteboard(offer: .link, content: "  https://example.com/page \n")
    let query = makeQuery(pasteboard: pasteboard)
    await query.start()
    let row = try #require(query.rows.first)
    guard case .open(let url, let incognito) = query.commit(row) else {
      Issue.record("expected the pasted link to open")
      return
    }
    #expect(url.url == "https://example.com/page")
    #expect(!incognito)
    #expect(pasteboard.reads == 1)
  }

  @Test(arguments: [
    "data:text/html,<script>alert(1)</script>",
    "javascript:alert(document.cookie)",
    " JaVaScRiPt:alert(1)",
    "blob:https://example.com/123",
    "file:///etc/passwd",
    "view-source:https://example.com",
    "java\u{200B}script:alert(1)",
  ])
  func `pasted script and local schemes never open`(text: String) async throws {
    let pasteboard = FakePasteboard(offer: .text, content: text)
    let query = makeQuery(pasteboard: pasteboard)
    await query.start()
    let row = try #require(query.rows.first)
    #expect(query.commit(row) == .refused)
  }

  @Test(arguments: [
    "data:text/html,<h1>hi</h1>",
    "javascript:alert(1)",
    "file:///private/var",
    "blob:https://a.example/1",
  ])
  func `typed script and local schemes never open`(text: String) {
    let query = makeQuery()
    query.update(text)
    #expect(query.commitTyped() == .refused)
  }

  @Test func `pasted text is capped before it becomes a search`() async throws {
    let huge = String(repeating: "a", count: 200_000)
    let pasteboard = FakePasteboard(offer: .text, content: huge)
    let query = makeQuery(pasteboard: pasteboard)
    await query.start()
    let row = try #require(query.rows.first)
    guard case .open(let url, _) = query.commit(row) else {
      Issue.record("expected a search to open")
      return
    }
    #expect(url.url.utf8.count < SearchInput.longestQuery + 64)
  }

  @Test func `a link wrapped over lines joins back together`() {
    #expect(SearchInput.pasted("https://example.com/a/very/\nlong/path") == "https://example.com/a/very/long/path")
    #expect(SearchInput.pasted("two words\nand more") == "two words and more")
  }

  @Test func `inline completion completes the typed text and stops on delete`() async {
    let omnibox = FakeOmnibox(remote: false, completion: { $0 == "git" ? "hub.com" : "" })
    let query = makeQuery(omnibox: omnibox)
    query.update("git")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { !query.completion.isEmpty }
    #expect(query.completion == "hub.com")
    guard case .open(let url, _) = query.commitTyped() else {
      Issue.record("expected the completed address to open")
      return
    }
    #expect(url.url == "https://github.com")
    query.update("git", isDeletion: true)
    #expect(query.completion.isEmpty)
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { omnibox.calls.count == 2 }
    #expect(omnibox.calls.last?.options.preventInline == true)
  }

  private func completing(_ omnibox: FakeOmnibox) async -> SearchQuery {
    let query = makeQuery(omnibox: omnibox)
    query.update("git")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { query.completion == "hub.com" }
    return query
  }

  @Test func `typing the next letters of the completion keeps the rest showing`() async {
    let query = await completing(FakeOmnibox(remote: false, completion: { "github.com".hasPrefix($0) && $0.count < 10 ? String("github.com".dropFirst($0.count)) : "" }))
    query.update("gith")
    #expect(query.completion == "ub.com")
    query.update("githU")
    #expect(query.completion == "b.com")
  }

  @Test func `typing a letter the completion does not expect clears it`() async {
    let query = await completing(FakeOmnibox(remote: false, completion: { $0 == "git" ? "hub.com" : "" }))
    query.update("gitl")
    #expect(query.completion.isEmpty)
  }

  @Test func `backspace removes the completion before any typed letter`() async {
    let omnibox = FakeOmnibox(remote: false, completion: { $0 == "git" ? "hub.com" : "" })
    let query = await completing(omnibox)
    #expect(query.dismissCompletion())
    #expect(query.text == "git")
    #expect(query.completion.isEmpty)
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { omnibox.calls.count == 2 }
    #expect(omnibox.calls.last?.options.preventInline == true)
    #expect(query.completion.isEmpty)
    #expect(!query.dismissCompletion())
  }

  @Test func `accepting the completion makes it typed text`() async {
    let query = await completing(FakeOmnibox(remote: false, completion: { $0 == "git" ? "hub.com" : "" }))
    #expect(query.acceptCompletion())
    #expect(query.text == "github.com")
    #expect(query.completion.isEmpty)
    #expect(!query.acceptCompletion())
  }

  @Test func `pasting over a completion keeps only the pasted text`() async {
    let query = await completing(FakeOmnibox(remote: false, completion: { $0 == "git" ? "hub.com" : "" }))
    query.dismissCompletion()
    query.update("git status docs")
    #expect(query.text == "git status docs")
    #expect(query.completion.isEmpty)
    guard case .open(let url, _) = query.commitTyped() else {
      Issue.record("expected a search for the pasted text")
      return
    }
    #expect(!url.url.contains("github.com"))
  }

  @Test func `VoiceOver hears the typed text and the suggested address`() {
    #expect(InlineCompletion.spoken(typed: "git", completion: "hub.com") == "git, suggested: github.com")
    #expect(InlineCompletion.spoken(typed: "git", completion: "") == "git")
  }

  @Test func `arrow keys walk up from the row nearest the field and return opens it`() async {
    let query = makeQuery(omnibox: FakeOmnibox(remote: true))
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { query.rows.count == 3 }
    query.moveHighlight(up: true)
    query.moveHighlight(up: true)
    #expect(query.highlighted == 1)
    query.moveHighlight(up: true)
    query.moveHighlight(up: true)
    #expect(query.highlighted == 2)
    query.moveHighlight(up: false)
    query.moveHighlight(up: false)
    query.moveHighlight(up: false)
    #expect(query.highlighted == nil)
    query.moveHighlight(up: true)
    query.moveHighlight(up: true)
    guard case .open(let url, _) = query.commitTyped() else {
      Issue.record("expected the highlighted row to open")
      return
    }
    #expect(url.url.hasSuffix("q=alpha"))
  }

  @Test func `under the command bar the rows hang below the field, so Down walks into them and Up walks back out`() async {
    let query = makeQuery(omnibox: FakeOmnibox(remote: true))
    query.update("swift")
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { sleeper.pending == 1 }
    sleeper.advance()
    await settle { query.rows.count == 3 }
    query.moveHighlight(up: true, rowsBelowField: true)
    #expect(query.highlighted == nil)
    query.moveHighlight(up: false, rowsBelowField: true)
    #expect(query.highlighted == 0)
    query.moveHighlight(up: false, rowsBelowField: true)
    query.moveHighlight(up: false, rowsBelowField: true)
    query.moveHighlight(up: false, rowsBelowField: true)
    #expect(query.highlighted == 2)
    query.moveHighlight(up: true, rowsBelowField: true)
    #expect(query.highlighted == 1)
    query.moveHighlight(up: true, rowsBelowField: true)
    query.moveHighlight(up: true, rowsBelowField: true)
    #expect(query.highlighted == nil)
  }

  @Test func `a calculator row copies its value`() {
    let row = SearchRow(id: "calc", kind: .calculator(expression: "2+2", value: "4"))
    #expect(makeQuery().commit(row) == .copy("4"))
  }

  @Test func `an open tab row switches to that tab`() {
    let row = SearchRow(id: "tab", kind: .page(url: "https://a.example/", title: "A", tabID: "t9"))
    #expect(makeQuery().commit(row) == .switchTab(id: "t9"))
  }

  @Test func `forgetting a remembered search removes it from the idle rows`() async {
    let omnibox = FakeOmnibox(idle: OmniboxIdle(recentSearches: ["one", "two"]))
    let query = makeQuery(omnibox: omnibox)
    await query.start()
    await query.forget("one")
    #expect(omnibox.forgotten == ["one"])
    #expect(query.rows.compactMap(\.queryText) == ["two"])
  }

  @Test func `incognito searches open on the incognito side`() {
    let query = makeQuery(incognito: true)
    query.update("swift")
    guard case .open(_, let incognito) = query.commitTyped() else {
      Issue.record("expected a search to open")
      return
    }
    #expect(incognito)
  }
}

struct SearchRowTests {
  @Test func `the typed prefix is measured case insensitively`() {
    let row = SearchRow(id: "q", kind: .query(text: "Swift Testing", url: "", bangEngine: nil, remembered: false))
    #expect(row.typedPrefixLength(for: "swift") == 5)
    #expect(row.typedPrefixLength(for: "Swift Testing") == nil)
    #expect(row.typedPrefixLength(for: "kotlin") == nil)
  }

  @Test func `rows carry the spec copy`() {
    #expect(SearchRow(id: "p", kind: .paste(.link)).detail == "Link You Copied")
    #expect(SearchRow(id: "p", kind: .paste(.text)).detail == "Text You Copied")
    #expect(SearchRow(id: "t", kind: .page(url: "https://a.example", title: "A", tabID: "1")).detail == "Switch to Tab")
    #expect(SearchRow(id: "b", kind: .query(text: "!w cats", url: "", bangEngine: "Wikipedia", remembered: false)).detail == "Search Wikipedia")
    #expect(SearchRow(id: "c", kind: .calculator(expression: "2*3", value: "6")).title == "= 6")
  }
}

struct SearchDismissTests {
  @Test(arguments: [
    (CGFloat(10), CGFloat(900), true),
    (CGFloat(300), CGFloat(-300), false),
    (CGFloat(100), CGFloat(200), true),
    (CGFloat(40), CGFloat(0), false),
    (CGFloat(120), CGFloat(0), true),
  ])
  func `drag dismissal follows the thresholds`(translation: CGFloat, velocity: CGFloat, dismisses: Bool) {
    #expect(SearchDismiss.shouldDismiss(translation: translation, velocity: velocity, height: 874) == dismisses)
  }

  @Test func `upward drag rubber bands within 36 points`() {
    #expect(SearchDismiss.offset(for: 40) == 40)
    #expect(SearchDismiss.offset(for: -1000) > -SearchDismiss.upwardLimit)
    #expect(SearchDismiss.offset(for: -10) < 0)
  }
}

struct SearchGeometryTests {
  @Test func `field height follows the text size and stays capped`() {
    #expect(SearchGeometry.fieldHeight(fontScale: 1) == 47.5)
    #expect(SearchGeometry.fieldHeight(fontScale: 0.8) == 47.5)
    #expect(abs(SearchGeometry.fieldHeight(fontScale: 3) - 47.5 * 1.35) < 0.001)
  }

  @Test func `without an anchor the field rises from a narrower capsule below it`() {
    let field = CGRect(x: 16, y: 500, width: 370, height: 47.5)
    let lead = SearchGeometry.leadFrame(anchor: nil, field: field)
    #expect(abs(lead.width - 222) < 0.001)
    #expect(lead.midX == field.midX)
    #expect(lead.minY == field.minY + 36)
  }

  @Test func `the morph starts exactly on the anchor so the fold lands where the control is`() {
    let field = CGRect(x: 16, y: 500, width: 370, height: 47.5)
    let anchor = CGRect(x: 100, y: 800, width: 200, height: 48)
    #expect(SearchGeometry.leadFrame(anchor: anchor, field: field) == anchor)
  }

  @Test func `halfway through the morph the capsule is halfway between the anchor and the field`() {
    let lead = CGRect(x: 300, y: 520, width: 48, height: 48)
    let field = CGRect(x: 16, y: 520, width: 370, height: 47.5)
    let frame = SearchGeometry.morphFrame(from: lead, to: field, progress: 0.5)
    #expect(frame.minX == 158)
    #expect(frame.width == 209)
    #expect(frame.midY == lead.midY + (field.midY - lead.midY) / 2)
  }

  @Test func `a spring overshoot past the field never gives the capsule a negative size`() {
    let lead = CGRect(x: 300, y: 520, width: 48, height: 48)
    let field = CGRect(x: 16, y: 520, width: 370, height: 47.5)
    let frame = SearchGeometry.morphFrame(from: field, to: lead, progress: 1.2)
    #expect(frame.width >= 0)
    #expect(frame.height >= 0)
  }

  @Test func `clear and voice accessories share one slot width and center distance to incognito`() throws {
    #expect(SearchGeometry.accessorySlot == HitTarget.minimum)
    #expect(SearchGeometry.accessoryLead == Spacing.small)
    #expect(SearchGeometry.accessoryCenterDistance == 38)
    let sources = URL(fileURLWithPath: #filePath)
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .appendingPathComponent("Sources/ArdiaSearch")
    let leaves = try String(contentsOf: sources.appendingPathComponent("Stage/SearchLeaves.swift"), encoding: .utf8)
    let toggle = try String(contentsOf: sources.appendingPathComponent("Field/IncognitoToggle.swift"), encoding: .utf8)
    let accessoriesStart = try #require(leaves.range(of: "private var accessories: some View")?.lowerBound)
    let accessoriesEnd = try #require(leaves.range(of: "IncognitoToggle(", range: accessoriesStart..<leaves.endIndex)?.upperBound)
    let accessoriesBlock = String(leaves[accessoriesStart..<accessoriesEnd])
    let helperEnd = try #require(toggle.range(of: "struct IncognitoToggle:")?.lowerBound)
    let helperBlock = String(toggle[..<helperEnd])
    #expect(helperBlock.contains(".padding(.leading, SearchGeometry.accessoryLead)"))
    #expect(helperBlock.contains(".frame(width: SearchGeometry.accessorySlot, height: SearchGeometry.accessorySlot)"))
    #expect(accessoriesBlock.contains("SearchFieldAccessoryButton("))
    #expect(accessoriesBlock.contains(#"title: "Clear Text""#))
    #expect(!accessoriesBlock.contains(".padding(.trailing,"))
    #expect(toggle.contains("SearchFieldAccessoryButton("))
    #expect(toggle.contains(#"title: "Voice Search""#))
  }
}
