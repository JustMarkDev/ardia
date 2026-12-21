import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct NavigationPolicyTests {
  nonisolated struct Case: Sendable, CustomTestStringConvertible {
    let url: String
    let mainFrame: Bool
    let download: Bool
    let user: Bool
    let route: LinkRoute

    var testDescription: String { "\(url) main:\(mainFrame) download:\(download) user:\(user)" }
  }

  nonisolated static let cases: [Case] = [
    Case(url: "https://example.com/", mainFrame: true, download: false, user: false, route: .web),
    Case(url: "http://127.0.0.1:8000/", mainFrame: true, download: false, user: false, route: .web),
    Case(url: "https://example.com/file.zip", mainFrame: true, download: true, user: true, route: .download),
    Case(url: "javascript:alert(1)", mainFrame: true, download: false, user: true, route: .blocked),
    Case(url: "javascript:void(0)", mainFrame: false, download: false, user: false, route: .web),
    Case(url: "vbscript:msgbox", mainFrame: true, download: false, user: true, route: .blocked),
    Case(url: "data:text/html,<script>alert(1)</script>", mainFrame: true, download: false, user: true, route: .blocked),
    Case(url: "data:text/plain,hello", mainFrame: true, download: true, user: true, route: .download),
    Case(url: "data:image/png;base64,AAAA", mainFrame: false, download: false, user: false, route: .web),
    Case(url: "blob:https://example.com/1234", mainFrame: true, download: false, user: true, route: .blocked),
    Case(url: "blob:https://example.com/1234", mainFrame: true, download: true, user: true, route: .download),
    Case(url: "file:///etc/passwd", mainFrame: true, download: false, user: true, route: .blocked),
    Case(url: "file:///etc/passwd", mainFrame: true, download: true, user: true, route: .blocked),
    Case(url: "file:///etc/passwd", mainFrame: false, download: false, user: false, route: .blocked),
    Case(url: "about:blank", mainFrame: true, download: false, user: false, route: .web),
    Case(url: "about:config", mainFrame: true, download: false, user: true, route: .blocked),
    Case(url: "tel:+15551234", mainFrame: true, download: false, user: true, route: .external(.phone)),
    Case(url: "mailto:a@b.c", mainFrame: true, download: false, user: false, route: .external(.mail)),
    Case(url: "sms:123", mainFrame: false, download: false, user: false, route: .blocked),
    Case(url: "itms-apps://apps.apple.com/app/id1", mainFrame: true, download: false, user: true, route: .external(.appStore)),
    Case(url: "https://apps.apple.com/app/id1", mainFrame: true, download: false, user: true, route: .external(.appStore)),
    Case(url: "https://apps.apple.com/app/id1", mainFrame: true, download: false, user: false, route: .web),
    Case(url: "zoommtg://join", mainFrame: true, download: false, user: true, route: .external(.other)),
    Case(url: "zoommtg://join", mainFrame: true, download: false, user: false, route: .blocked),
  ]

  @Test(arguments: cases)
  func `routes every scheme the way the decision record says`(_ item: Case) throws {
    let url = try #require(URL(string: item.url))
    let request = NavigationRequest(url: url, isMainFrame: item.mainFrame, shouldDownload: item.download, isUserInitiated: item.user)
    #expect(NavigationPolicy.route(request) == item.route)
  }

  @Test func `a request without a URL or scheme is blocked`() {
    #expect(NavigationPolicy.route(NavigationRequest(url: nil, isMainFrame: true)) == .blocked)
    #expect(NavigationPolicy.route(NavigationRequest(url: URL(string: "example"), isMainFrame: true)) == .blocked)
  }

  @Test func `an oversized URL is blocked before it reaches WebKit`() throws {
    let url = try #require(URL(string: "https://example.com/?q=" + String(repeating: "a", count: NavigationPolicy.longestUrl)))
    #expect(NavigationPolicy.route(NavigationRequest(url: url, isMainFrame: true)) == .blocked)
  }

  @Test func `page links accept only http and https with a host`() {
    #expect(NavigationPolicy.pageLink("https://example.com/a") != nil)
    #expect(NavigationPolicy.pageLink("http://127.0.0.1:8000") != nil)
    #expect(NavigationPolicy.pageLink("https://") == nil)
    #expect(NavigationPolicy.pageLink("file:///tmp/x") == nil)
    #expect(NavigationPolicy.pageLink("data:text/html,hi") == nil)
    #expect(NavigationPolicy.pageLink("") == nil)
  }

  @Test func `an Incognito page can never hand a link to Ardia's own scheme`() throws {
    let link = try #require(URL(string: "ardiarust://open?url=https%3A%2F%2Ftracker.example%2F%3Fid%3D1"))
    #expect(NavigationPolicy.route(NavigationRequest(url: link, isMainFrame: true, isUserInitiated: true, isPrivate: true)) == .blocked)
    #expect(NavigationPolicy.route(NavigationRequest(url: link, isMainFrame: true, isUserInitiated: true)) == .external(.other))
    let upper = try #require(URL(string: "ARDIA://open?url=https%3A%2F%2Fa.example%2F"))
    #expect(NavigationPolicy.route(NavigationRequest(url: upper, isMainFrame: true, isUserInitiated: true, isPrivate: true)) == .blocked)
  }

  nonisolated struct AppLinkCase: Sendable, CustomTestStringConvertible {
    let name: String
    let page: String?
    let target: String
    var linkTap = true
    var redirect = false
    var isPrivate = false
    var mainFrame = true
    var download = false
    let triesApp: Bool

    var testDescription: String { name }
  }

  nonisolated static let appLinkCases: [AppLinkCase] = [
    AppLinkCase(name: "a tapped link to another site", page: "https://news.example.com/story", target: "https://www.youtube.com/watch?v=1", triesApp: true),
    AppLinkCase(name: "a tapped link within the same site", page: "https://www.youtube.com/", target: "https://m.youtube.com/watch?v=1", triesApp: false),
    AppLinkCase(name: "a same site link on a two part suffix", page: "https://www.bbc.co.uk/", target: "https://news.bbc.co.uk/1", triesApp: false),
    AppLinkCase(name: "a sibling under a two part suffix", page: "https://shop.co.uk/", target: "https://maps.co.uk/", triesApp: true),
    AppLinkCase(name: "a tap in an Incognito tab", page: "https://a.example/", target: "https://www.youtube.com/", isPrivate: true, triesApp: false),
    AppLinkCase(name: "a redirect after the tap", page: "https://a.example/", target: "https://www.youtube.com/", redirect: true, triesApp: false),
    AppLinkCase(name: "a navigation the page started", page: "https://a.example/", target: "https://www.youtube.com/", linkTap: false, triesApp: false),
    AppLinkCase(name: "a link inside a frame", page: "https://a.example/", target: "https://www.youtube.com/", mainFrame: false, triesApp: false),
    AppLinkCase(name: "a link that downloads", page: "https://a.example/", target: "https://files.example/app.zip", download: true, triesApp: false),
    AppLinkCase(name: "a plain http link", page: "https://a.example/", target: "http://www.youtube.com/", triesApp: false),
    AppLinkCase(name: "a tap on a page without a host", page: "about:blank", target: "https://www.youtube.com/", triesApp: false),
    AppLinkCase(name: "an App Store link keeps its own prompt", page: "https://a.example/", target: "https://apps.apple.com/app/id1", triesApp: false),
  ]

  @Test(arguments: appLinkCases)
  func `only a fresh tap to another site in a normal tab asks apps first`(_ item: AppLinkCase) throws {
    let target = try #require(URL(string: item.target))
    let request = NavigationRequest(
      url: target, isMainFrame: item.mainFrame, shouldDownload: item.download, isUserInitiated: item.linkTap, isPrivate: item.isPrivate,
      isLinkTap: item.linkTap, isRedirect: item.redirect)
    #expect(NavigationPolicy.triesAppFirst(request, from: item.page.flatMap(URL.init(string:))) == item.triesApp)
  }

  @Test func `the app banner tag names an App Store app only for its own page`() throws {
    let page = try #require(URL(string: "https://www.youtube.com/watch?v=1#t=3"))
    let app = try #require(PageApp(meta: "app-id=544007664, app-argument=vnd.youtube://watch?v=1", page: page))
    #expect(app.storeURL?.absoluteString == "https://apps.apple.com/app/id544007664")
    #expect(app.isFor(try #require(URL(string: "https://www.youtube.com/watch?v=1"))))
    #expect(!app.isFor(try #require(URL(string: "https://www.youtube.com/watch?v=2"))))
    #expect(PageApp(meta: "app-argument=x", page: page) == nil)
    #expect(PageApp(meta: "app-id=12ab", page: page) == nil)
    #expect(PageApp(meta: "app-id=1234567890123", page: page) == nil)
    #expect(PageApp(meta: "app-id=", page: page) == nil)
  }
}

@Suite struct AppLinkMissesTests {
  @Test func `a host without an app is skipped until the answer goes stale`() {
    let start = ContinuousClock.now
    var misses = AppLinkMisses()
    misses.insert("example.com", at: start)
    #expect(misses.contains("example.com", at: start + .seconds(599)))
    #expect(!misses.contains("example.com", at: start + AppLinkMisses.lifetime))
    #expect(!misses.contains("other.com", at: start))
  }

  @Test func `a full list forgets the oldest host first`() {
    let start = ContinuousClock.now
    var misses = AppLinkMisses()
    for index in 0..<AppLinkMisses.limit {
      misses.insert("host\(index).com", at: start + .milliseconds(index))
    }
    misses.insert("new.com", at: start + .seconds(1))
    #expect(!misses.contains("host0.com", at: start + .seconds(1)))
    #expect(misses.contains("host1.com", at: start + .seconds(1)))
    #expect(misses.contains("new.com", at: start + .seconds(1)))
  }

  @Test(arguments: [
    ("https://amazon.com/gp/help/customer", true),
    ("https://amazon.com/gp/help/customer#section", true),
    ("https://amazon.com/gp/help/returns", false),
    ("https://amazon.com/gp/product/B000123", false),
    ("https://amazon.com/dp/B000123", false),
    ("https://amazon.com/", false),
  ])
  func `a miss only skips the same URL`(address: String, skipped: Bool) throws {
    let missedURL = try #require(URL(string: "https://Amazon.com/gp/help/customer"))
    let missed = try #require(AppLinkMisses.key(for: missedURL))
    let url = try #require(URL(string: address))
    let key = try #require(AppLinkMisses.key(for: url))
    let start = ContinuousClock.now
    var misses = AppLinkMisses()
    misses.insert(missed, at: start)
    #expect(misses.contains(key, at: start) == skipped)
  }

  @Test func `encoded slashes stay distinct from path separators`() throws {
    let encodedURL = try #require(URL(string: "https://example.com/a%2Fb"))
    let plainURL = try #require(URL(string: "https://example.com/a/b"))
    let encoded = try #require(AppLinkMisses.key(for: encodedURL))
    let plain = try #require(AppLinkMisses.key(for: plainURL))
    #expect(encoded != plain)
  }
}
