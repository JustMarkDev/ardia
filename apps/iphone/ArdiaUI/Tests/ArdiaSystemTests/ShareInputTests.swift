import ArdiaSystem
import Foundation
import Testing

struct ShareInputTests {
  let gate = SwiftLinkGate()

  @Test func safariPageResultBecomesThePageWithItsTitle() {
    let item = ShareInput.resolve([.page(url: "https://user:pw@en.wikipedia.org/wiki/Lisbon", title: "Lisbon - Wikipedia")], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.link == CheckedLink(url: "https://en.wikipedia.org/wiki/Lisbon", host: "en.wikipedia.org"))
    #expect(item.title == "Lisbon - Wikipedia")
  }

  @Test(arguments: ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,hi", "blob:https://a.example/x", "vbscript:x", "about:blank"])
  func refusedSchemesAreReported(text: String) {
    let item = ShareInput.resolve([.url(text)], contextTitle: "", source: .shareExtension, gate: gate)
    guard case .refused(let scheme) = item.content else {
      Issue.record("expected refused, got \(item.content)")
      return
    }
    #expect(text.hasPrefix(scheme + ":"))
  }

  @Test func refusedSchemeTypedAsTextIsReported() {
    let item = ShareInput.resolve([.text("  javascript:alert(1)")], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.content == .refused(scheme: "javascript"))
  }

  @Test func plainTextWithoutLinksIsNothing() {
    let item = ShareInput.resolve([.text("just some words")], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.content == .nothing)
  }

  @Test func textWithOneLinkUsesTheRestAsTitle() {
    let item = ShareInput.resolve([.text("Read this https://example.com/story")], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.link?.url == "https://example.com/story")
    #expect(item.title == "Read this")
  }

  @Test func severalLinksAreCappedAtTen() {
    let text = (1...14).map { "https://site\($0).example/" }.joined(separator: " ")
    let item = ShareInput.resolve([.text(text)], contextTitle: "", source: .shareExtension, gate: gate)
    guard case .links(let links) = item.content else {
      Issue.record("expected links")
      return
    }
    #expect(links.count == ShareInput.linkLimit)
    #expect(links.first?.host == "site1.example")
  }

  @Test func duplicateLinksCollapse() {
    let item = ShareInput.resolve([.url("https://a.example/"), .url("https://a.example/")], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.link?.url == "https://a.example/")
  }

  @Test func overlongURLIsRefused() {
    let long = "https://a.example/" + String(repeating: "a", count: LinkRules.longestLink)
    let item = ShareInput.resolve([.url(long)], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.link == nil)
  }

  @Test func titlesAreCappedAt300() {
    let item = ShareInput.resolve([.page(url: "https://a.example/", title: String(repeating: "t", count: 2000))], contextTitle: "", source: .shareExtension, gate: gate)
    #expect(item.title.count == LinkRules.longestTitle)
  }

  @Test func contextTitleIsUsedWhenThePageHasNone() {
    let item = ShareInput.resolve([.url("https://a.example/")], contextTitle: "From Notes", source: .shareExtension, gate: gate)
    #expect(item.title == "From Notes")
  }

  @Test func rawTextOverOneMebibyteIsDropped() {
    #expect(ShareInput.text(from: String(repeating: "a", count: ShareInput.rawTextLimit + 1)) == nil)
  }

  @Test func textIsCutToSixtyFourKibibytesOnACharacterBoundary() throws {
    let loaded = try #require(ShareInput.text(from: String(repeating: "é", count: ShareInput.textLimit)))
    guard case .text(let text) = loaded else {
      Issue.record("expected text")
      return
    }
    #expect(text.utf8.count <= ShareInput.textLimit)
    #expect(text.utf8.count >= ShareInput.textLimit - 1)
    #expect(text.allSatisfy { $0 == "é" })
  }

  @Test func preprocessingResultsAreReadDefensively() {
    #expect(ShareInput.page(from: ["other": 1]) == nil)
    #expect(ShareInput.page(from: [ShareInput.preprocessingKey: ["url": 5]]) == nil)
    let long = String(repeating: "a", count: LinkRules.longestLink + 1)
    #expect(ShareInput.page(from: [ShareInput.preprocessingKey: ["url": long]]) == nil)
    #expect(ShareInput.page(from: [ShareInput.preprocessingKey: ["url": "https://a.example/"]]) == .page(url: "https://a.example/", title: ""))
  }

  @Test func theGateSeesTheMatchingSource() {
    struct SourceRecorder: ExternalLinkGate {
      let expected: ExternalSource
      func check(_ text: String, source: ExternalSource) -> CheckedLink? {
        source == expected ? CheckedLink(cleaning: text) : nil
      }
    }
    let item = ShareInput.resolve([.url("https://a.example/")], contextTitle: "", source: .actionExtension, gate: SourceRecorder(expected: .actionExtension))
    #expect(item.link != nil)
  }
}
