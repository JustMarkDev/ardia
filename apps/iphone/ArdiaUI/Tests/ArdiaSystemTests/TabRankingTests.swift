import ArdiaSystem
import Foundation
import Testing

struct TabRankingTests {
  let tabs = [
    IntentTab(id: "old", title: "Swift Forums", url: "https://forums.swift.org/", lastActiveMs: 10),
    IntentTab(id: "new", title: "Weather", url: "https://weather.example/swift", lastActiveMs: 300),
    IntentTab(id: "mid", title: "Swift Evolution", url: "https://github.com/swiftlang/swift-evolution", lastActiveMs: 200),
    IntentTab(id: "tie-b", title: "Tie", url: "https://b.example/", lastActiveMs: 50),
    IntentTab(id: "tie-a", title: "Tie", url: "https://a.example/", lastActiveMs: 50),
  ]

  @Test func suggestionsAreMostRecentFirstAndCapped() {
    #expect(TabRanking.recent(tabs, limit: 3).map(\.id) == ["new", "mid", "tie-a"])
    #expect(TabRanking.recent(tabs, limit: 0).isEmpty)
    #expect(TabRanking.recent(tabs, limit: -1).isEmpty)
  }

  @Test func titleMatchesComeBeforeAddressMatchesThenRecency() {
    #expect(TabRanking.matching("swift", in: tabs, limit: 10).map(\.id) == ["mid", "old", "new"])
    #expect(TabRanking.matching("SWIFT", in: tabs, limit: 2).map(\.id) == ["mid", "old"])
  }

  @Test func blankOrControlOnlyQueriesFallBackToRecentTabs() {
    #expect(TabRanking.matching(" \n\u{202E} ", in: tabs, limit: 2).map(\.id) == ["new", "mid"])
  }

  @Test func theSpotlightCapKeepsTheMostRecentTabs() {
    let many = (0..<(SpotlightFingerprints.limit + 5)).map {
      IntentTab(id: "t\($0)", title: "T", url: "https://t\($0).example/", lastActiveMs: Int64($0))
    }
    let kept = SpotlightFingerprints.indexable(many)
    #expect(kept.count == SpotlightFingerprints.limit)
    #expect(kept.first?.id == "t\(SpotlightFingerprints.limit + 4)")
    #expect(!kept.contains { $0.id == "t0" })
  }
}
