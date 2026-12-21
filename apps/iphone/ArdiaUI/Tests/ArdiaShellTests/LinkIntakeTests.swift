import Foundation
import SwiftUI
import Testing
@testable import ArdiaShell

struct SignedWith: LinkSigning {
  let key: String
  func isSigned(_ components: URLComponents) -> Bool {
    (components.queryItems ?? []).filter { $0.name == LinkIntake.signatureName }.compactMap(\.value) == [key]
  }
}

struct LinkIntakeTests {
  let core = PreviewCoreServices()

  func intake(signedKey: String = "secret") -> LinkIntake {
    LinkIntake(core: core, signer: SignedWith(key: signedKey))
  }

  func receive(_ text: String) throws -> Result<ReceivedLink, LinkRefusal> {
    intake().receive(url: try #require(URL(string: text)))
  }

  @Test func `default browser links open as from another app with credentials stripped`() throws {
    let received = try receive("https://user:pw@example.com/a?b=1").get()
    #expect(received.origin == .defaultBrowser)
    guard case .open(let url) = received.link else { Issue.record("not open"); return }
    #expect(url.url == "https://example.com/a?b=1")
    #expect(url.fromAnotherApp)
  }

  @Test func `unsigned open is external input`() throws {
    let received = try receive("ardiarust://open?url=https%3A%2F%2Fexample.com").get()
    #expect(received.origin == .unsignedDeepLink)
    guard case .open(let url) = received.link else { Issue.record("not open"); return }
    #expect(url.fromAnotherApp)
  }

  @Test func `signed open is first party`() throws {
    let received = try receive("ardiarust://open?url=https%3A%2F%2Fexample.com&sig=secret").get()
    #expect(received.origin == .signedDeepLink)
  }

  @Test func `two keys never count as signed`() throws {
    #expect(try receive("ardiarust://voice?sig=secret&sig=secret").get().origin == .unsignedDeepLink)
  }

  @Test(arguments: [
    "ardiarust://open?url=javascript%3Aalert(1)",
    "ardiarust://open?url=data%3Atext%2Fhtml%2C1",
    "ardiarust://open?url=file%3A%2F%2F%2Fetc%2Fpasswd",
    "ardiarust://open?url=blob%3Ahttps%3A%2F%2Fx",
    "ardiarust://open?url=ardiarust%3A%2F%2Fsettings",
    "ardiarust://open?url=mailto%3Aa%40b.c",
    "ardiarust://open?url=https%3A%2F%2F",
    "ardiarust://open?url=https%3A%2F%2Fa.com%2F%E2%80%AEevil",
    "ardiarust://open",
    "ardiarust://nowhere",
    "ftp://example.com",
    "ardiarust://tab/..%2F..",
  ])
  func `hostile and malformed links are refused`(text: String) throws {
    #expect(throws: LinkRefusal.self) { try receive(text).get() }
  }

  @Test func `overlong links are refused before parsing`() throws {
    let long = "https://example.com/" + String(repeating: "a", count: LinkIntake.longestLink)
    #expect(try receive(long) == .failure(.tooLong))
  }

  @Test func `unsigned voice and incognito only open the search field`() throws {
    #expect(try receive("ardiarust://voice").get().link == .search(query: nil))
    #expect(try receive("ardiarust://incognito").get().link == .search(query: nil))
    #expect(try receive("ardiarust://voice?sig=secret").get().link == .voiceSearch)
    #expect(try receive("ardiarust://incognito?sig=secret").get().link == .incognito)
  }

  @Test func `search queries are flattened and clamped`() throws {
    #expect(try receive("ardiarust://search?q=%20hello%0Aworld%20").get().link == .search(query: "hello world"))
    #expect(try receive("ardiarust://search?q=").get().link == .search(query: nil))
    #expect(try receive("ardiarust://SEARCH").get().link == .search(query: nil))
    #expect(LinkIntake.flatQuery(String(repeating: "é", count: 3000)).utf16.count == LinkIntake.longestQuery)
  }

  @Test func `tab ids must be clean`() throws {
    #expect(try receive("ardiarust://tab/ABC-123").get().link == .tab(id: "abc-123"))
    #expect(!LinkIntake.isCleanID(String(repeating: "a", count: 129)))
    #expect(!LinkIntake.isCleanID(""))
    #expect(!LinkIntake.isCleanID("a b"))
  }

  @Test func `handoff takes only web pages`() throws {
    let intake = intake()
    #expect(try intake.receive(handoff: URL(string: "https://apple.com")).get().origin == .handoff)
    #expect(throws: LinkRefusal.self) { try intake.receive(handoff: URL(string: "file:///tmp/x")).get() }
    #expect(intake.receive(handoff: nil) == .failure(.badParameter))
  }

  @Test func `recent opens drop a repeat within ten seconds and forget after`() {
    var recent = RecentOpens()
    let start = ContinuousClock.now
    let first = recent.admit("https://a", at: start)
    let repeated = recent.admit("https://a", at: start + .seconds(9))
    let later = recent.admit("https://a", at: start + .seconds(10))
    for index in 0..<20 { _ = recent.admit("https://\(index)", at: start + .seconds(11)) }
    let evicted = recent.admit("https://0", at: start + .seconds(11))
    #expect(first)
    #expect(!repeated)
    #expect(later)
    #expect(evicted)
  }

  @Test(arguments: [
    ("example.com", UrlSource.typed, "https://example.com"),
    ("  https://x.org  ", .pasted, "https://x.org"),
  ])
  func `typed text becomes a page`(text: String, source: UrlSource, expected: String) throws {
    #expect(try PreviewUrlGate.validate(text, source: source).url == expected)
  }

  @Test func `typed internal pages are allowed but never from outside`() throws {
    #expect(try PreviewUrlGate.validate("about:blank", source: .typed).kind == .internal)
    #expect(throws: CoreError.invalidInput(field: "url", reason: .internalPageFromOutside)) {
      try PreviewUrlGate.validate("ardiarust://settings", source: .widget)
    }
    #expect(throws: CoreError.invalidInput(field: "url", reason: .blockedScheme)) {
      try PreviewUrlGate.validate("data:text/html,hi", source: .pasted)
    }
    #expect(throws: CoreError.invalidInput(field: "url", reason: .malformed)) {
      try PreviewUrlGate.validate("two words", source: .typed)
    }
  }
}
