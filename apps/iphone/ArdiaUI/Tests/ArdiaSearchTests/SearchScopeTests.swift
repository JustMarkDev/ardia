import ArdiaShell
import Foundation
import Testing
@testable import ArdiaSearch

struct SearchScopeTests {
  static let youtube = OmniboxScope(
    kind: .site, name: "YouTube", host: "youtube.com", url: "https://www.youtube.com/results?search_query=%s", customSiteId: "yt-1")
  static let wiki = OmniboxScope(kind: .engine, name: "Wikipedia", host: "wikipedia.org", url: "https://en.wikipedia.org/w/index.php?search=%s", engineId: "wiki")

  let sleeper = ManualSleeper()

  func makeQuery(omnibox: FakeOmnibox, incognito: Bool = false) -> SearchQuery {
    let sleeper = sleeper
    return SearchQuery(
      core: PreviewCoreServices(),
      omnibox: omnibox,
      fetcher: FakeFetcher(),
      pasteboard: FakePasteboard(offer: nil, content: nil),
      incognito: incognito,
      sleep: { try await sleeper.sleep($0) },
      nowMs: { 1_000 }
    )
  }

  func scoped() -> (FakeOmnibox, SearchQuery) {
    let omnibox = FakeOmnibox(remote: false, warm: true, keywordScopes: ["yt": Self.youtube, "wikipedia.org": Self.wiki])
    return (omnibox, makeQuery(omnibox: omnibox))
  }

  @Test func `a shortcut followed by a space enters that site's scope and empties the field`() {
    let (omnibox, query) = scoped()
    query.update("y")
    query.update("yt")
    query.update("yt ")
    #expect(query.scope == Self.youtube)
    #expect(query.text.isEmpty)
    #expect(query.completion.isEmpty)
    #expect(query.rows.isEmpty)
    #expect(query.offeredScope == nil)
    #expect(query.placeholder == "Search YouTube")
    #expect(omnibox.warmCalls.map(\.query) == ["y", "yt"])
  }

  @Test func `a domain keyword also scopes the search`() {
    let (_, query) = scoped()
    query.update("wikipedia.org")
    query.update("wikipedia.org ")
    #expect(query.scope == Self.wiki)
  }

  @Test func `an unknown word followed by a space stays plain text`() {
    let (_, query) = scoped()
    query.update("swift")
    query.update("swift ")
    #expect(query.scope == nil)
    #expect(query.text == "swift ")
    #expect(query.placeholder == SearchFieldCopy.placeholder)
  }

  @Test func `only a single typed space enters a scope, never a paste, a deletion or a second space`() {
    let (_, query) = scoped()
    query.update("yt cats")
    #expect(query.scope == nil)
    query.update("yt  ", isDeletion: true)
    query.update("yt ", isDeletion: true)
    #expect(query.scope == nil)
    query.update("yt  ")
    #expect(query.scope == nil)
    query.update("")
    query.update(" ")
    #expect(query.scope == nil)
  }

  @Test func `pasting a single space after a shortcut stays plain text while typing one still scopes`() {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ", isPaste: true)
    #expect(query.scope == nil)
    #expect(query.text == "yt ")
    query.update("yt", isDeletion: true)
    query.update("yt ")
    #expect(query.scope == Self.youtube)
    #expect(query.text.isEmpty)
  }

  @Test func `typing inside a scope offers one search row for that site and skips the core`() throws {
    let (omnibox, query) = scoped()
    query.update("yt")
    query.update("yt ")
    let calls = omnibox.warmCalls.count
    query.update("c")
    query.update("cats")
    #expect(omnibox.warmCalls.count == calls)
    #expect(omnibox.calls.isEmpty)
    #expect(sleeper.durations.isEmpty)
    let row = try #require(query.rows.first)
    #expect(query.rows.count == 1)
    #expect(row.queryText == "cats")
    #expect(row.detail == "Search YouTube")
    #expect(query.completion.isEmpty)
  }

  @Test func `submitting inside a scope opens the site's own search page`() throws {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ")
    query.update("lofi beats")
    guard case .open(let url, let incognito) = query.commitTyped() else {
      Issue.record("Expected the scoped search to open")
      return
    }
    #expect(url.url == "https://www.youtube.com/results?search_query=lofi%20beats")
    #expect(!incognito)
  }

  @Test func `the highlighted scoped row opens the same scoped page`() throws {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ")
    query.update("cats")
    query.moveHighlight(up: true)
    guard case .open(let url, _) = query.commitTyped() else {
      Issue.record("Expected the scoped row to open")
      return
    }
    #expect(url.url == "https://www.youtube.com/results?search_query=cats")
  }

  @Test func `an empty scoped submit does nothing and a blocked scheme is refused`() {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ")
    #expect(query.commitTyped() == .nothing)
    query.update("javascript:alert(1)")
    #expect(query.rows.isEmpty)
    #expect(query.commitTyped() == .refused)
  }

  @Test func `incognito scoped searches open incognito`() {
    let omnibox = FakeOmnibox(remote: false, keywordScopes: ["yt": Self.youtube])
    let query = makeQuery(omnibox: omnibox, incognito: true)
    query.update("yt")
    query.update("yt ")
    #expect(!query.showsIncognitoCaption)
    query.update("cats")
    guard case .open(_, let incognito) = query.commitTyped() else {
      Issue.record("Expected the scoped search to open")
      return
    }
    #expect(incognito)
  }

  @Test func `leaving a scope gives back the text that entered it`() {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ")
    #expect(query.leaveScope())
    #expect(query.scope == nil)
    #expect(query.text == "yt ")
    #expect(query.placeholder == SearchFieldCopy.placeholder)
    #expect(!query.leaveScope())
  }

  @Test func `leaving a scope after typing drops the typed words with the scope`() {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ")
    query.update("cats")
    #expect(query.leaveScope())
    #expect(query.text == "yt ")
    #expect(query.rows.allSatisfy { $0.detail != "Search YouTube" })
  }

  @Test func `a matching single word is offered as a scope and accepting it scopes the field`() {
    let omnibox = FakeOmnibox(remote: false, warm: true, offeredScopes: ["youtube.com": Self.youtube], completion: { $0 == "you" ? "tube.com" : "" })
    let query = makeQuery(omnibox: omnibox)
    query.update("you")
    #expect(query.completion == "tube.com")
    #expect(query.offeredScope == Self.youtube)
    #expect(query.acceptOfferedScope())
    #expect(query.scope == Self.youtube)
    #expect(query.offeredScope == nil)
    #expect(query.text.isEmpty)
    #expect(query.leaveScope())
    #expect(query.text == "youtube.com")
    #expect(query.completion.isEmpty)
  }

  @Test func `no offer is made for several words, empty text or while already scoped`() {
    let omnibox = FakeOmnibox(remote: false, warm: true, keywordScopes: ["yt": Self.youtube], offeredScopes: ["yt": Self.youtube])
    let query = makeQuery(omnibox: omnibox)
    #expect(query.offeredScope == nil)
    #expect(!query.acceptOfferedScope())
    query.update("yt")
    #expect(query.offeredScope == Self.youtube)
    query.update("yt cats")
    #expect(query.offeredScope == nil)
    query.update("yt")
    query.update("yt ")
    #expect(query.scope == Self.youtube)
    query.update("yt")
    #expect(query.offeredScope == nil)
    #expect(!query.acceptOfferedScope())
  }

  @Test func `dismissing the inline completion re-offers against the bare text`() {
    let omnibox = FakeOmnibox(remote: false, warm: true, offeredScopes: ["youtube.com": Self.youtube], completion: { $0 == "you" ? "tube.com" : "" })
    let query = makeQuery(omnibox: omnibox)
    query.update("you")
    #expect(query.offeredScope == Self.youtube)
    #expect(query.dismissCompletion())
    #expect(query.offeredScope == nil)
  }

  @Test func `scopes hide pins and the incognito caption`() {
    let (_, query) = scoped()
    query.update("yt")
    query.update("yt ")
    #expect(!query.showsPins)
    #expect(!query.showsIncognitoCaption)
  }

  @Test func `the keyword-by-space rule matches the Mac`() {
    #expect(SearchScopeEntry.keywordBySpace(typed: "yt", next: "yt ") == "yt")
    #expect(SearchScopeEntry.keywordBySpace(typed: "yt ", next: "yt  ") == nil)
    #expect(SearchScopeEntry.keywordBySpace(typed: "", next: " ") == nil)
    #expect(SearchScopeEntry.keywordBySpace(typed: "  ", next: "   ") == nil)
    #expect(SearchScopeEntry.keywordBySpace(typed: "yt", next: "ytc") == nil)
    #expect(SearchScopeEntry.keywordBySpace(typed: "yt", next: "yt c") == nil)
  }

  @Test func `scope names shorten for the pill and pick a symbol by kind`() {
    #expect(SearchScopeLook.shortName("  YouTube ") == "YouTube")
    let long = SearchScopeLook.shortName("The Extremely Long Site Name Archive")
    #expect(long.count == SearchScopeLook.longestName)
    #expect(long.hasSuffix("…"))
    #expect(SearchScopeLook.symbol(for: .site) == "globe")
    #expect(SearchScopeLook.symbol(for: .history) == "clock.arrow.circlepath")
    #expect(SearchScopeLook.symbol(for: .engine) == "magnifyingglass")
    #expect(SearchScopeLook.offerTitle(Self.youtube) == "Search YouTube")
    #expect(SearchScopeLook.leaveLabel(Self.youtube) == "Stop Searching YouTube")
  }

  @Test func `omniboxes without site searches never scope and refuse saves`() throws {
    let query = SearchQuery(core: PreviewCoreServices(), fetcher: FakeFetcher(), pasteboard: FakePasteboard(offer: nil, content: nil), sleep: { _ in }, nowMs: { 1 })
    query.update("yt")
    query.update("yt ")
    #expect(query.scope == nil)
    #expect(query.offeredScope == nil)
    let preview = PreviewOmnibox()
    #expect(preview.siteSearches().isEmpty)
    #expect(preview.keywordScope("yt") == nil)
    #expect(preview.offeredScope(typed: "yt", completion: "") == nil)
    #expect(preview.scopedSearchURL(Self.youtube, query: "cats") == nil)
    #expect(try preview.saveSiteSearch(id: nil, name: "YouTube", keyword: "yt", url: Self.youtube.url, brandColor: "") == .refused(OmniboxSiteSearchCopy.unavailable))
    #expect(try !preview.removeSiteSearch(id: "yt-1"))
  }
}
