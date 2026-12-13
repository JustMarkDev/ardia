import ArdiaSystem
import Foundation
import Testing

struct SnapshotTests {
  @Test func aSavedSnapshotRoundTrips() throws {
    let scratch = try ScratchDirectory()
    let store = SnapshotStore(directory: scratch.url.appending(path: "System"))
    #expect(store.save(SystemDemo.macTabs))
    #expect(store.load() == SystemDemo.macTabs.sanitized())
  }

  @Test(arguments: [Data(), Data("not json".utf8), Data("{}".utf8), Data("[1,2]".utf8), Data(#"{"version":"1"}"#.utf8)])
  func malformedDataGivesTheEmptySnapshot(data: Data) {
    #expect(SnapshotStore.decode(data) == .empty)
  }

  @Test func anotherVersionIsIgnored() throws {
    var future = SystemDemo.snapshot
    future.version = SystemSnapshot.currentVersion + 1
    let data = try JSONEncoder().encode(future)
    #expect(SnapshotStore.decode(data) == .empty)
  }

  @Test func missingCollectionsDecodeAsEmpty() {
    let snapshot = SnapshotStore.decode(Data(#"{"version":1,"isSyncEnabled":true}"#.utf8))
    #expect(snapshot.isSyncEnabled)
    #expect(snapshot.macs.isEmpty)
  }

  @Test func oversizedFilesAreNotRead() throws {
    let scratch = try ScratchDirectory()
    let store = SnapshotStore(directory: scratch.url)
    var snapshot = SystemDemo.snapshot
    snapshot.color = "plum"
    var data = try JSONEncoder().encode(snapshot)
    data.append(Data(repeating: 0x20, count: SnapshotStore.sizeLimit))
    try data.write(to: store.file)
    #expect(store.load() == .empty)
    #expect(SnapshotStore.decode(data) == .empty)
  }

  @Test func aMissingFileIsEmpty() throws {
    let scratch = try ScratchDirectory()
    #expect(SnapshotStore(directory: scratch.url).load() == .empty)
  }

  @Test func sanitizingDropsBadEntriesAndCapsCounts() {
    let macs = (0..<12).map { SystemMac(id: "mac-\($0)", name: "Mac \($0)") } + [SystemMac(id: "bad/id", name: "x"), SystemMac(id: "mac-0", name: "Dupe")]
    let spaces = [
      SystemSpace(id: "s1", name: "  Work\u{202E}\n", color: "NotAColor!", receivers: ["mac-0", "ghost", "mac-0"]),
      SystemSpace(id: "", name: "Empty id"),
      SystemSpace(id: "s2", name: "", color: "#abcdef", icon: "   "),
    ]
    let tabs = [
      SystemTab(title: "ok", url: "https://a.example/"),
      SystemTab(title: "js", url: "javascript:alert(1)"),
      SystemTab(title: "ok again", url: "https://a.example/"),
    ] + (0..<20).map { SystemTab(title: "t\($0)", url: "https://t\($0).example/") }
    let snapshot = SystemSnapshot(isSyncEnabled: true, macs: macs, spaces: spaces, macTabs: [SystemDeviceTabs(device: macs[0], tabs: tabs)]).sanitized()
    #expect(snapshot.macs.count == SystemSnapshot.macLimit)
    #expect(Set(snapshot.macs.map(\.id)).count == snapshot.macs.count)
    #expect(snapshot.spaces.map(\.id) == ["s1", "s2"])
    #expect(snapshot.spaces[0].name == "Work")
    #expect(snapshot.spaces[0].color == nil)
    #expect(snapshot.spaces[0].receivers == ["mac-0"])
    #expect(snapshot.spaces[1].name == "Space")
    #expect(snapshot.spaces[1].color == "#ABCDEF")
    #expect(snapshot.spaces[1].icon == nil)
    let kept = snapshot.macTabs[0].tabs
    #expect(kept.count == SystemSnapshot.tabLimitPerDevice)
    #expect(kept.allSatisfy { $0.url.hasPrefix("https://") })
  }

  @Test func encodingRefusesSnapshotsOverTheCap() {
    let tabs = (0..<8).map { SystemTab(title: String(repeating: "t", count: 300), url: "https://example.com/" + String(repeating: "a", count: 30_000) + "\($0)") }
    let devices = (0..<8).map { SystemDeviceTabs(device: SystemMac(id: "m\($0)", name: "M"), tabs: tabs) }
    let snapshot = SystemSnapshot(isSyncEnabled: true, macs: devices.map(\.device), macTabs: devices)
    #expect(SnapshotStore.encode(snapshot) == nil)
  }

  @Test func recentTabsLeaveOutIncognitoAndBlankTabsAndPutTheLatestFirst() {
    let candidates = [
      SystemTabCandidate(id: "old", title: "Old", url: "https://old.example/", isPrivate: false, lastActiveMs: 1),
      SystemTabCandidate(id: "secret", title: "Secret", url: "https://secret.example/", isPrivate: true, lastActiveMs: 99),
      SystemTabCandidate(id: "blank", title: "", url: "", isPrivate: false, lastActiveMs: 50),
      SystemTabCandidate(id: "file", title: "File", url: "file:///etc/passwd", isPrivate: false, lastActiveMs: 40),
      SystemTabCandidate(id: "new", title: "New", url: "https://new.example/", isPrivate: false, lastActiveMs: 30),
      SystemTabCandidate(id: "bad/id", title: "Bad", url: "https://bad.example/", isPrivate: false, lastActiveMs: 20),
    ] + (0..<12).map { SystemTabCandidate(id: "t\($0)", title: "T", url: "https://t\($0).example/", isPrivate: false, lastActiveMs: 0) }
    let recent = SystemTabCandidate.recentTabs(candidates)
    #expect(recent.prefix(2).map(\.tabID) == ["new", "old"])
    #expect(recent.count == SystemSnapshot.recentTabLimit)
    #expect(!recent.contains { $0.url.contains("secret") || $0.url.contains("bad") || $0.tabID == "blank" || $0.tabID == "file" })
  }

  @Test func phoneTabsSurviveARoundTripAndOlderFilesStillDecode() throws {
    let scratch = try ScratchDirectory()
    let store = SnapshotStore(directory: scratch.url)
    var snapshot = SystemDemo.phoneTabs
    snapshot.recentTabs.append(SystemTab(title: "No Id", url: "https://noid.example/"))
    snapshot.pinnedSites.append(SystemTab(title: "Script", url: "javascript:alert(1)"))
    #expect(store.save(snapshot))
    let loaded = store.load()
    #expect(loaded.recentTabs == SystemDemo.phoneTabs.recentTabs)
    #expect(loaded.pinnedSites == SystemDemo.phoneTabs.pinnedSites)
    let older = SnapshotStore.decode(Data(#"{"version":1,"isSyncEnabled":true,"macTabs":[]}"#.utf8))
    #expect(older.recentTabs.isEmpty && older.pinnedSites.isEmpty)
  }
}
