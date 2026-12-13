import ArdiaShell
import Foundation
import Testing

struct HandoffRulesTests {
  @Test func incognitoPagesAreNeverAdvertised() {
    #expect(HandoffRules.webpage(URL(string: "https://example.com/"), isPrivate: true) == nil)
  }

  @Test(arguments: ["file:///etc/hosts", "ardiarust://settings", "about:blank", "data:text/html,x", "https:///nohost"])
  func onlyWebPagesAreAdvertised(raw: String) {
    #expect(HandoffRules.webpage(URL(string: raw), isPrivate: false) == nil)
  }

  @Test func credentialsAreStrippedAndHugeLinksDropped() {
    #expect(HandoffRules.webpage(URL(string: "https://me:pw@example.com/a?b=1"), isPrivate: false)?.absoluteString == "https://example.com/a?b=1")
    let huge = URL(string: "https://example.com/" + String(repeating: "a", count: HandoffRules.longestLink))
    #expect(HandoffRules.webpage(huge, isPrivate: false) == nil)
  }
}
