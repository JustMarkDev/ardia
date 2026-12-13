import ArdiaDesign
import ArdiaShell
import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct AddressFitTests {
  @Test func `the registrable host is kept whole`() {
    #expect(PageHost.registrable("expired.badssl.com") == "badssl.com")
    #expect(PageHost.registrable("news.bbc.co.uk") == "bbc.co.uk")
    #expect(PageHost.registrable("example.com") == "example.com")
    #expect(PageHost.registrable("127.0.0.1") == "127.0.0.1")
  }

  @Test func `candidates drop leading subdomains one at a time and never the registrable host`() {
    #expect(PageHost.fittingCandidates("a.b.example.co.uk") == ["a.b.example.co.uk", "…b.example.co.uk", "…example.co.uk"])
    #expect(PageHost.fittingCandidates("expired.badssl.com") == ["expired.badssl.com", "…badssl.com"])
    #expect(PageHost.fittingCandidates("badssl.com") == ["badssl.com"])
    #expect(PageHost.fittingCandidates("New Tab") == ["New Tab"])
  }
}

@Suite struct PageZoomTests {
  @Test func `zoom steps clamp at both ends and reset to 100 percent`() {
    var zoom = PageZoom.standard
    #expect(zoom.percent == 100)
    for _ in 0..<20 { zoom = zoom.applying(.zoomIn) }
    #expect(!zoom.canZoomIn)
    #expect(zoom.percent == 300)
    for _ in 0..<20 { zoom = zoom.applying(.zoomOut) }
    #expect(!zoom.canZoomOut)
    #expect(zoom.percent == 50)
    #expect(zoom.applying(.reset) == .standard)
  }
}

@Suite struct ReaderArticleTests {
  private static let paragraph = String(repeating: "word ", count: 70)

  @Test func `a long article parses into blocks with reading time`() throws {
    let body: [String: Any] = [
      "title": "Notes", "byline": "Ada", "site": "Field Notes", "lead": "https://example.com/a.jpg",
      "blocks": [["k": "h2", "t": "Start"], ["k": "p", "t": Self.paragraph], ["k": "p", "t": Self.paragraph], ["k": "img", "src": "/b.jpg", "t": "Cap"]],
    ]
    let article = try #require(ReaderArticle.parse(body, pageURL: URL(string: "https://example.com/post"), allowsImages: true))
    #expect(article.blocks.count == 4)
    #expect(article.source == "Field Notes · Ada")
    #expect(article.minutes == 1)
    #expect(article.blocks.last == .image(URL(string: "https://example.com/b.jpg")!, caption: "Cap"))
  }

  @Test(arguments: ["Lisbon - Wikipedia", "Lisbon | Wikipedia", "Wikipedia: Lisbon", "LISBON"])
  func `the page heading is shown once when the title only adds the site name`(title: String) throws {
    let body: [String: Any] = ["title": title, "blocks": [["k": "h1", "t": "Lisbon"], ["k": "p", "t": Self.paragraph + Self.paragraph]]]
    let article = try #require(ReaderArticle.parse(body, pageURL: nil, allowsImages: false))
    #expect(article.title == "Lisbon")
    #expect(article.blocks.count == 1)
    #expect(article.blocks.allSatisfy { if case .paragraph = $0 { true } else { false } })
  }

  @Test func `a heading that differs from the title stays in the article`() throws {
    let body: [String: Any] = ["title": "Lisbon travel guide", "blocks": [["k": "h1", "t": "Lisbon"], ["k": "p", "t": Self.paragraph + Self.paragraph]]]
    let article = try #require(ReaderArticle.parse(body, pageURL: nil, allowsImages: false))
    #expect(article.title == "Lisbon travel guide")
    #expect(article.blocks.count == 2)
  }

  @Test func `short pages are not articles`() {
    #expect(ReaderArticle.parse(["blocks": [["k": "p", "t": "Too short."]]], pageURL: nil, allowsImages: true) == nil)
  }

  @Test func `images are dropped when not allowed or not https`() throws {
    let body: [String: Any] = ["blocks": [["k": "p", "t": Self.paragraph + Self.paragraph], ["k": "img", "src": "http://x.test/a.png"], ["k": "img", "src": "https://x.test/a.png"]]]
    let private_ = try #require(ReaderArticle.parse(body, pageURL: nil, allowsImages: false))
    #expect(private_.blocks.count == 1)
    let open = try #require(ReaderArticle.parse(body, pageURL: nil, allowsImages: true))
    #expect(open.blocks.count == 2)
  }

  @Test func `text is cleaned of control and bidi characters`() {
    #expect(ReaderArticle.clean("a\u{202E}b\u{0000}  c\n d", limit: 100) == "a b c d")
  }
}

@Suite struct ReaderPreferencesTests {
  @Test func `text size steps clamp`() {
    var preferences = ReaderPreferences()
    #expect(preferences.bodySize == 19)
    for _ in 0..<10 { preferences = preferences.grown() }
    #expect(!preferences.canGrow)
    #expect(abs(preferences.bodySize - 30.4) < 0.001)
    #expect(ReaderPreferences(step: -4).step == 0)
  }
}

@Suite struct LoginReportTests {
  private static let token = String(repeating: "ab", count: 16)

  @Test func `well formed reports parse`() {
    #expect(LoginReport.parse(["kind": "focus"]) == .focus)
    #expect(LoginReport.parse(["kind": "submit", "armed": Self.token, "field": Self.token, "username": "sam", "password": "pw"])
      == .submit(armed: Self.token, field: Self.token, username: "sam", password: "pw"))
  }

  @Test func `extra keys, bad tokens and oversized fields are refused`() {
    #expect(LoginReport.parse(["kind": "focus", "x": 1]) == nil)
    #expect(LoginReport.parse(["kind": "submit", "armed": "ABC", "field": Self.token, "username": "", "password": "pw"]) == nil)
    #expect(LoginReport.parse(["kind": "submit", "armed": Self.token, "field": Self.token, "username": "", "password": String(repeating: "p", count: 4097)]) == nil)
    #expect(LoginReport.parse(["kind": "submit", "armed": Self.token, "field": Self.token, "username": "", "password": ""]) == nil)
  }

  @Test func `origins are https only and keep non default ports`() {
    #expect(LoginOrigin(url: URL(string: "http://example.com")) == nil)
    #expect(LoginOrigin(url: URL(string: "https://www.Example.com/login"))?.value == "https://www.example.com")
    #expect(LoginOrigin(url: URL(string: "https://example.com:8443/"))?.value == "https://example.com:8443")
    #expect(LoginOrigin(url: URL(string: "https://www.example.com"))?.host == "example.com")
  }

  @Test func `arming refuses foreign tokens and floods`() {
    var arming = LoginArming(token: Self.token)
    let other = String(repeating: "cd", count: 16)
    let mine = LoginReport.submit(armed: Self.token, field: Self.token, username: "", password: "p")
    let foreign = arming.accepts(.submit(armed: other, field: other, username: "", password: "p"), at: 0)
    #expect(!foreign)
    let firstFive = (0..<5).map { arming.accepts(mine, at: Double($0)) }
    #expect(firstFive == [true, true, true, true, true])
    let sixth = arming.accepts(mine, at: 5)
    #expect(!sixth)
    let later = arming.accepts(mine, at: 11)
    #expect(later)
    #expect(LoginArming.freshToken().count == 32)
  }

  @Test func `the never list keeps the newest 500 origins`() throws {
    var list = NeverSaveList()
    for index in 0..<510 { list.add(try #require(LoginOrigin(url: URL(string: "https://site\(index).test")))) }
    #expect(list.origins.count == 500)
    #expect(list.contains(try #require(LoginOrigin(url: URL(string: "https://site509.test")))))
    #expect(!list.contains(try #require(LoginOrigin(url: URL(string: "https://site0.test")))))
  }
}

@Suite struct PastHistorySwipeRulesTests {
  @Test func `only edge starts with a mostly horizontal move become a swipe`() {
    #expect(PastHistorySwipeRules.startsAtEdge(x: 20))
    #expect(!PastHistorySwipeRules.startsAtEdge(x: 30))
    #expect(PastHistorySwipeRules.decide(dx: 5, dy: 1) == .undecided)
    #expect(PastHistorySwipeRules.decide(dx: 17, dy: 10) == .swipe)
    #expect(PastHistorySwipeRules.decide(dx: 15, dy: 10) == .refuse)
    #expect(PastHistorySwipeRules.decide(dx: -20, dy: 0) == .refuse)
  }

  @Test func `commit uses hysteresis and flicks`() {
    #expect(!PastHistorySwipeRules.isArmed(distance: 70, wasArmed: false))
    #expect(PastHistorySwipeRules.isArmed(distance: 70, wasArmed: true))
    #expect(PastHistorySwipeRules.commits(distance: 80, velocity: 0, wasArmed: true))
    #expect(!PastHistorySwipeRules.commits(distance: 80, velocity: -100, wasArmed: true))
    #expect(PastHistorySwipeRules.commits(distance: 55, velocity: 700, wasArmed: false))
    #expect(!PastHistorySwipeRules.commits(distance: 40, velocity: 900, wasArmed: false))
  }
}

@Suite struct DownloadActivityPacingTests {
  @Test func `small downloads never start an activity`() {
    #expect(!DownloadActivityPacing.wanted(expected: 500_000, received: 0))
    #expect(DownloadActivityPacing.wanted(expected: 5_000_000, received: 0))
    #expect(DownloadActivityPacing.wanted(expected: nil, received: 2_000_000))
  }

  @Test func `updates wait a second and a five percent step`() {
    var pacing = DownloadActivityPacing()
    let results = [
      pacing.shouldUpdate(received: 0, expected: 100, at: 0),
      pacing.shouldUpdate(received: 50, expected: 100, at: 0.5),
      pacing.shouldUpdate(received: 3, expected: 100, at: 2),
      pacing.shouldUpdate(received: 10, expected: 100, at: 2),
      pacing.shouldUpdate(received: 100, expected: 100, at: 3.1),
    ]
    #expect(results == [true, false, false, true, true])
  }

  @Test func `a slow download still refreshes before the activity goes stale`() {
    var pacing = DownloadActivityPacing()
    let results = [
      pacing.shouldUpdate(received: 0, expected: 1000, at: 0),
      pacing.shouldUpdate(received: 10, expected: 1000, at: 14),
      pacing.shouldUpdate(received: 11, expected: 1000, at: 15),
    ]
    #expect(results == [true, false, true])
    #expect(DownloadActivityPacing.refresh < DownloadActivityPacing.staleAfter)
  }
}

@Suite struct DownloadProgressThrottleTests {
  @Test func `progress passes on a one percent step or after 100 ms and the last byte always passes`() {
    var throttle = DownloadProgressThrottle()
    let steps: [(Int64, TimeInterval, Bool)] = [
      (0, 0, true),
      (5, 0.01, false),
      (5, 0.02, false),
      (10, 0.03, true),
      (15, 0.05, false),
      (16, 0.14, true),
      (1000, 0.15, true),
      (1000, 0.5, false),
    ]
    let results = steps.map { throttle.admits(received: $0.0, expected: 1000, at: $0.1) }
    #expect(results == steps.map(\.2))
  }

  @Test func `unknown sizes pass at most every 100 ms and a newly known size passes at once`() {
    var throttle = DownloadProgressThrottle()
    let results = [
      throttle.admits(received: 1, expected: nil, at: 0),
      throttle.admits(received: 900_000, expected: nil, at: 0.05),
      throttle.admits(received: 900_001, expected: 2_000_000, at: 0.06),
      throttle.admits(received: 900_002, expected: 2_000_000, at: 0.07),
      throttle.admits(received: 900_003, expected: nil, at: 0.2),
    ]
    #expect(results == [true, false, true, false, true])
  }

  @Test func `a burst of a thousand callbacks forwards at most one per percent`() {
    var throttle = DownloadProgressThrottle()
    let forwarded = (0..<1000).filter { tick in
      throttle.admits(received: Int64(tick) * 1000, expected: 1_000_000, at: Double(tick) * 0.001)
    }
    let finished = throttle.admits(received: 1_000_000, expected: 1_000_000, at: 1.0005)
    #expect(forwarded.count <= 101)
    #expect(finished)
  }
}

@Suite struct SummaryInputTests {
  @Test func `short pages are skipped and long paragraphs respect the summary budget`() {
    var page = ReadableContent(
      url: "https://example.org", title: "Example", siteName: "", paragraphs: ["too few words"],
      html: "", wordCount: 3, isArticle: true)
    #expect(!PageSummaryDigest.isSummarizable(page))
    page.paragraphs = [String(repeating: "lorem ", count: 5000)]
    page.wordCount = 5000
    #expect(PageSummaryDigest.isSummarizable(page))
    let excerpt = ResearchDigest.excerpt(page.paragraphs, query: page.title, characterBudget: 2000)
    #expect(excerpt.count == 2000)
  }
}

@Suite struct ReaderTitleTests {
  private static let paragraph = String(repeating: "word ", count: 140)

  @Test func `a missing title comes from the leading heading`() throws {
    let body: [String: Any] = ["blocks": [["k": "h2", "t": "Estuary"], ["k": "p", "t": Self.paragraph]]]
    let article = try #require(ReaderArticle.parse(body, pageURL: nil, allowsImages: false))
    #expect(article.title == "Estuary")
    #expect(article.blocks.count == 1)
  }
}

@MainActor @Suite struct SiteMemoryTests {
  private func store() -> SiteStore {
    let name = "wp2-tests-" + UUID().uuidString
    return SiteStore(defaults: UserDefaults(suiteName: name) ?? .standard, now: { Date(timeIntervalSince1970: 1) })
  }

  @Test func `an accepted prompt is remembered and then granted without asking`() throws {
    let sites = store()
    let memory = SitePermissionMemory(sites: sites)
    let site = try #require(SitePermissionOrigin(scheme: "https", host: "Meet.Example.com", port: 0))
    let kinds = SitePermissionMemory.kinds(camera: true, microphone: true)
    #expect(!memory.isRemembered(kinds, for: site, isPrivate: false))
    memory.remember(kinds, for: site, isPrivate: false)
    #expect(memory.isRemembered(kinds, for: site, isPrivate: false))
    #expect(memory.isRemembered([.camera], for: site, isPrivate: false))
    #expect(!memory.isRemembered([.location], for: site, isPrivate: false))
    #expect(sites.permissions(for: "meet.example.com") == [.camera, .microphone])
  }

  @Test func `private tabs never store or reuse a decision and http never qualifies`() throws {
    let sites = store()
    let memory = SitePermissionMemory(sites: sites)
    let site = try #require(SitePermissionOrigin(scheme: "https", host: "example.com", port: 8443))
    #expect(site.origin == "https://example.com:8443")
    memory.remember([.location], for: site, isPrivate: true)
    #expect(sites.grants.isEmpty)
    memory.remember([.location], for: site, isPrivate: false)
    #expect(!memory.isRemembered([.location], for: site, isPrivate: true))
    #expect(SitePermissionOrigin(scheme: "http", host: "example.com", port: 0) == nil)
  }

  @Test func `zoom is stored per site, private zoom stays in memory, and 100 percent clears it`() {
    let sites = store()
    let memory = SiteZoomMemory(sites: sites)
    memory.store(PageZoom(scale: 1.5), for: "www.example.com", isPrivate: false)
    #expect(memory.zoom(for: "example.com", isPrivate: false).percent == 150)
    #expect(sites.sites["example.com"]?.pageZoom == 1.5)
    memory.store(PageZoom(scale: 2.5), for: "example.com", isPrivate: true)
    #expect(memory.zoom(for: "example.com", isPrivate: true).percent == 250)
    #expect(sites.sites["example.com"]?.pageZoom == 1.5)
    memory.store(.standard, for: "example.com", isPrivate: false)
    #expect(sites.sites["example.com"] == nil)
    #expect(memory.zoom(for: "other.test", isPrivate: false) == .standard)
  }

  @Test func `stored scales snap to the nearest zoom step`() {
    #expect(PageZoom(scale: 1.6).percent == 150)
    #expect(PageZoom(scale: nil) == .standard)
    #expect(PageZoom(scale: -1) == .standard)
  }
}
