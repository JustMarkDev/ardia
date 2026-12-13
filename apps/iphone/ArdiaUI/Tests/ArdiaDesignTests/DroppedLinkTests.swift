import Foundation
import Testing
@testable import ArdiaDesign

struct DroppedLinkTests {
  @Test func `a drop opens the first web link and skips everything else`() throws {
    let urls = try [
      "javascript:alert(1)", "file:///etc/hosts", "data:text/html,hi", "ardiarust://open?url=x", "https:///nohost",
      "https://example.com/a", "http://second.example/",
    ].map { try #require(URL(string: $0)) }
    #expect(DroppedLink.first(urls)?.absoluteString == "https://example.com/a")
    #expect(DroppedLink.first(Array(urls.prefix(5))) == nil)
    #expect(DroppedLink.first([]) == nil)
  }

  @Test(arguments: ["HTTPS://Example.com", "http://localhost:8080/x"])
  func `scheme case and ports are accepted`(text: String) {
    #expect(DroppedLink.url(text) != nil)
  }
}
