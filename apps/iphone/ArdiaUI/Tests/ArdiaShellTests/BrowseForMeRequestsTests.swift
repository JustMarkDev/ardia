import Foundation
import Testing
@testable import ArdiaShell

@Suite struct BrowseForMeRequestsTests {
  @Test func `a browse request keeps the trimmed query and its privacy`() {
    let requests = BrowseForMeRequests()
    #expect(requests.browse("  best espresso grinder  ", isPrivate: true))
    #expect(requests.latest?.kind == .browse(query: "best espresso grinder", isPrivate: true))
  }

  @Test func `blank queries are refused and long ones are capped`() {
    let requests = BrowseForMeRequests()
    #expect(!requests.browse("   ", isPrivate: false))
    #expect(requests.latest == nil)
    #expect(requests.browse(String(repeating: "a", count: 2000), isPrivate: false))
    if case .browse(let query, _) = requests.latest?.kind { #expect(query.count == BrowseForMeRequests.longestQuery) } else { Issue.record("no request") }
  }

  @Test func `finishing an older request leaves a newer one in place`() throws {
    let requests = BrowseForMeRequests()
    requests.browse("first", isPrivate: false)
    let first = try #require(requests.latest)
    requests.openSettings()
    requests.finish(first)
    #expect(requests.latest?.kind == .settings)
    requests.finish(try #require(requests.latest))
    #expect(requests.latest == nil)
  }
}
