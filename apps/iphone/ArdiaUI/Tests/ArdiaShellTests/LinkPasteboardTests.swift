#if canImport(UIKit)
import Foundation
import Testing
import UIKit
@testable import ArdiaShell

@Suite struct LinkPasteboardTests {
  @Test func `a private link stays on this device and expires`() throws {
    let now = Date(timeIntervalSince1970: 1_000)
    let options = LinkPasteboard.options(isPrivate: true, now: now)
    #expect(options[.localOnly] as? Bool == true)
    #expect(options[.expirationDate] as? Date == now.addingTimeInterval(LinkPasteboard.privateLifetime))
    #expect(LinkPasteboard.options(isPrivate: false).isEmpty)
  }

  @Test func `a private copy still pastes as a link`() throws {
    let pasteboard = UIPasteboard.withUniqueName()
    defer { UIPasteboard.remove(withName: pasteboard.name) }
    let url = try #require(URL(string: "https://private.example/a"))
    LinkPasteboard.copy(url, isPrivate: true, to: pasteboard)
    #expect(pasteboard.url == url)
    #expect(pasteboard.string == url.absoluteString)
  }
}
#endif
