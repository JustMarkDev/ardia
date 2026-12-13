import ArdiaDesign
import ArdiaSystem
import Foundation
import Testing

struct ShareTargetsTests {
  @Test func spacesRankByRecentUseThenSelectionThenOrder() {
    let mac = Fixtures.mac
    let a = SystemSpace(id: "a", name: "A", receivers: ["mac-1"])
    let b = SystemSpace(id: "b", name: "B", isSelected: true, receivers: ["mac-1"])
    let c = SystemSpace(id: "c", name: "C", receivers: ["mac-1"])
    let snapshot = SystemSnapshot(isSyncEnabled: true, macs: [mac], spaces: [a, b, c])
    #expect(ShareTargets.spaces(for: mac, in: snapshot, recents: ShareRecents()).map(\.id) == ["b", "a", "c"])
    let recents = ShareRecents().noting(spaceId: "c", macId: "mac-1", key: "k", atMs: 1)
    #expect(ShareTargets.spaces(for: mac, in: snapshot, recents: recents).map(\.id) == ["c", "b", "a"])
  }

  @Test func onlyMacsThatReceiveASpaceAreTargets() {
    let lonely = SystemMac(id: "mac-2", name: "Other")
    let snapshot = SystemSnapshot(isSyncEnabled: true, macs: [Fixtures.mac, lonely], spaces: [Fixtures.work])
    #expect(ShareTargets.macs(in: snapshot).map(\.id) == ["mac-1"])
    #expect(ShareTargets.macs(in: SystemSnapshot(isSyncEnabled: false, macs: [Fixtures.mac])).isEmpty)
    #expect(ShareTargets.macs(in: SystemSnapshot(isSyncEnabled: true, macs: [lonely])).map(\.id) == ["mac-2"])
  }

  @Test func thePreferredMacIsTheLastOneUsed() {
    let other = SystemMac(id: "mac-2", name: "Other")
    let recents = ShareRecents(macId: "mac-2")
    #expect(ShareTargets.preferredMac(in: [Fixtures.mac, other], recents: recents) == other)
    #expect(ShareTargets.preferredMac(in: [Fixtures.mac, other], recents: ShareRecents(macId: "gone")) == Fixtures.mac)
  }

  @Test(arguments: [
    ("MacBook Pro", "MacBook Pro"),
    ("Luke’s MacBook Pro (Work, 2026)", "Luke’s MacBo…Work, 2026)"),
    (String(repeating: "a", count: 24), String(repeating: "a", count: 24)),
  ])
  func titleNamesTruncateInTheMiddle(name: String, expected: String) {
    let shown = ShareTargets.titleName(name)
    #expect(shown == expected)
    #expect(shown.count <= ShareTargets.titleNameLimit)
  }

  @Test func searchFiltersByName() {
    #expect(ShareTargets.filter([Fixtures.work, Fixtures.home], query: " wo ").map(\.id) == ["work"])
    #expect(ShareTargets.filter([Fixtures.work, Fixtures.home], query: "").count == 2)
  }

  @Test func searchAppearsAboveEightSpaces() {
    let spaces = (0..<9).map { SystemSpace(id: "s\($0)", name: "S\($0)", receivers: ["mac-1"]) }
    let model = Fixtures.model()
    model.show(Fixtures.page, snapshot: SystemSnapshot(isSyncEnabled: true, macs: [Fixtures.mac], spaces: Array(spaces.prefix(8))))
    #expect(!model.isSearchable)
    model.show(Fixtures.page, snapshot: SystemSnapshot(isSyncEnabled: true, macs: [Fixtures.mac], spaces: spaces))
    #expect(model.isSearchable)
  }

  @Test func titlesFollowTheShareState() {
    let model = Fixtures.model()
    #expect(model.title == .app)
    model.show(Fixtures.page, snapshot: .empty)
    #expect(model.title == .anyMac)
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    #expect(model.title == .mac("MacBook Pro"))
  }

  @Test func recentsStayBounded() {
    var recents = ShareRecents()
    for index in 0..<100 { recents = recents.noting(spaceId: "s\(index)", macId: "m", key: "k\(index)", atMs: Int64(index)) }
    #expect(recents.uses.count == ShareRecents.limit)
    #expect(recents.uses.first?.spaceId == "s99")
    let encoded = try? JSONEncoder().encode(recents)
    #expect((encoded?.count ?? .max) <= ShareRecents.encodedLimit)
  }

  @Test func repeatWindowIgnoresClockSkew() {
    let recents = ShareRecents(lastSend: .init(key: "k", atMs: 10_000))
    #expect(recents.isRepeat("k", nowMs: 15_000))
    #expect(!recents.isRepeat("k", nowMs: 20_000))
    #expect(!recents.isRepeat("k", nowMs: 5_000))
    #expect(!recents.isRepeat("other", nowMs: 15_000))
  }

  @Test(arguments: SpacePreset.allCases)
  func swatchesMatchTheDesignPresets(preset: SpacePreset) {
    #expect(SpaceSwatch.hex(for: preset.rawValue) == UInt32(preset.swatch.hexString.dropFirst(), radix: 16))
  }

  @Test func unknownSwatchesFallBack() {
    #expect(SpaceSwatch.hex(for: "#12345") == SpaceSwatch.fallback)
    #expect(SpaceSwatch.hex(for: "#7676F0") == 0x7676F0)
    #expect(SpaceSwatch.hex(for: nil) == SpaceSwatch.fallback)
  }
}
