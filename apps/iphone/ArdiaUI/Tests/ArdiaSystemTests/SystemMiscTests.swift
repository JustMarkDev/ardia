import ArdiaSystem
import Foundation
import Testing

struct SpotlightTests {
  let a = IntentTab(id: "a", title: "A", url: "https://a.example/", lastActiveMs: 1)
  let b = IntentTab(id: "b", title: "B", url: "https://b.example/", lastActiveMs: 2)

  @Test func theFirstRunResetsAndIndexesEverything() {
    let change = SpotlightFingerprints.change(from: nil, to: .of([a, b]))
    #expect(change.resetsIndex)
    #expect(change.indexed == ["a", "b"])
  }

  @Test func onlyChangedAndRemovedTabsAreTouched() {
    let renamed = IntentTab(id: "a", title: "A2", url: a.url, lastActiveMs: 5)
    let c = IntentTab(id: "c", title: "C", url: "https://c.example/", lastActiveMs: 3)
    let change = SpotlightFingerprints.change(from: .of([a, b]), to: .of([renamed, c]))
    #expect(!change.resetsIndex)
    #expect(change.indexed == ["a", "c"])
    #expect(change.removed == ["b"])
  }

  @Test func activityAloneDoesNotReindex() {
    let touched = IntentTab(id: "a", title: "A", url: a.url, lastActiveMs: 99)
    #expect(SpotlightFingerprints.change(from: .of([a]), to: .of([touched])).isEmpty)
  }

  @Test func unsafeTabsAreNeverIndexed() {
    let file = IntentTab(id: "f", title: "F", url: "file:///etc", lastActiveMs: 1)
    let odd = IntentTab(id: "x y", title: "X", url: "https://x.example/", lastActiveMs: 1)
    #expect(SpotlightFingerprints.of([a, file, odd, a]).values.keys.sorted() == ["a"])
  }

  @Test func fingerprintsRoundTripThroughDefaults() throws {
    let suite = "ardia.system.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    #expect(SpotlightFingerprints.load(from: defaults) == nil)
    let fingerprints = SpotlightFingerprints.of([a, b])
    fingerprints.save(to: defaults)
    #expect(SpotlightFingerprints.load(from: defaults) == fingerprints)
  }
}

struct QuickActionTests {
  @Test(arguments: [
    ("com.shivamhwp.ardiarust.search", SystemRequest.search(query: nil)),
    ("com.shivamhwp.ardiarust.voice", .voiceSearch),
    ("com.shivamhwp.ardiarust.incognito", .incognito),
  ])
  func typesMapToRequests(type: String, request: SystemRequest) throws {
    #expect(try #require(QuickAction(type: type)).request == request)
  }

  @Test func unknownTypesAreIgnored() {
    #expect(QuickAction(type: "com.shivamhwp.ardiarust.open") == nil)
    #expect(QuickAction(type: "") == nil)
    #expect(QuickAction(type: "search") == nil)
    #expect(QuickAction(type: "com.ardia.browser.ios.search") == nil)
  }

  @Test(arguments: QuickAction.allCases)
  func publishedTypesRoundTrip(action: QuickAction) {
    #expect(QuickAction(type: action.type) == action)
  }

  @Test func onlyVoiceSearchIsPublishedAndOnlyWhenVoiceWorks() {
    #expect(QuickAction.dynamic(voiceAvailable: true) == [.voiceSearch])
    #expect(QuickAction.dynamic(voiceAvailable: false).isEmpty)
  }
}

struct SystemLinkTests {
  @Test func linksUseTheAppGrammar() {
    #expect(SystemLink.search(query: nil).url()?.absoluteString == "ardiarust://search")
    #expect(SystemLink.search(query: "a&b=c").url()?.absoluteString == "ardiarust://search?q=a%26b%3Dc")
    #expect(SystemLink.macTabs.url()?.absoluteString == "ardiarust://mac-tabs")
    #expect(SystemLink.tab(id: "abc-1").url()?.absoluteString == "ardiarust://tab/abc-1")
    #expect(SystemLink.tab(id: "../x").url() == nil)
  }

  @Test func overlongLinksAreNotBuilt() {
    #expect(SystemLink.open(url: "https://a.example/" + String(repeating: "a", count: LinkRules.longestLink)).url() == nil)
  }

  @Test func widgetTabRowsOpenSignedAndFallBackToMacTabs() throws {
    let key = try #require(LinkKey.generate())
    let row = try #require(MacTabsLayout.link(for: SystemTab(title: "", url: "https://a.example/"), key: key))
    #expect(row.host() == "open")
    #expect(key.signs(row))
    let bad = try #require(MacTabsLayout.link(for: SystemTab(title: "", url: "javascript:x"), key: key))
    #expect(bad.host() == "mac-tabs")
  }

  @Test func widgetSectionsFitTheRowBudget() {
    let medium = MacTabsLayout.sections(SystemDemo.macTabs, size: .medium, roomyType: true)
    #expect(medium.count == 1)
    #expect(medium[0].tabs.count == 3)
    let large = MacTabsLayout.sections(SystemDemo.macTabs, size: .large, roomyType: true)
    #expect(large.map(\.tabs.count) == [5, 1])
    let largeType = MacTabsLayout.sections(SystemDemo.macTabs, size: .large, roomyType: false)
    #expect(largeType.map(\.tabs.count).reduce(0, +) + largeType.count - 1 <= 6)
  }
}
