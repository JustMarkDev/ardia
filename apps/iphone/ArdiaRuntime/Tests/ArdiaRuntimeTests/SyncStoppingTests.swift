import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("Unfinished sync stops")
struct SyncStoppingTests {
  let scratch: Scratch
  let sync: URL

  init() throws {
    scratch = try Scratch()
    sync = scratch.paths.sync
  }

  func pairing(_ id: String, ghosts: [String] = []) -> SyncPairing {
    SyncPairing(deviceId: id, deviceName: "iPhone", folderBookmark: Data([1, 2, 3]), folderName: "Ardia Sync", folderIdentity: "abc", ghosts: ghosts)
  }

  @Test("A second stop keeps the first device as a ghost")
  func secondStopKeepsFirstAsGhost() throws {
    defer { scratch.remove() }
    try SyncStopping.record(pairing("first", ghosts: ["old"]), directory: sync)
    try SyncStopping.record(pairing("second", ghosts: ["older"]), directory: sync)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending?.deviceId == "second")
    #expect(stopping.ghosts == ["first", "old", "older"])
    #expect(stopping.deviceIds == ["second", "first", "old", "older"])
  }

  @Test("Ghosts added later keep the pending stop")
  func ghostsKeepPending() throws {
    defer { scratch.remove() }
    try SyncStopping.ghost([], directory: sync)
    #expect(SyncStopping.load(directory: sync) == nil)
    try SyncStopping.record(pairing("pending"), directory: sync)
    try SyncStopping.ghost(["pending", "elsewhere", "elsewhere", "../bad"], directory: sync)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending?.deviceId == "pending")
    #expect(stopping.ghosts == ["elsewhere"])
  }

  @Test("A landed stop forgets the device but keeps the ghosts for the next pairing")
  func landedKeepsGhosts() throws {
    defer { scratch.remove() }
    try SyncStopping.record(pairing("pending", ghosts: ["ghost"]), directory: sync)
    try SyncStopping.landed("someone-else", directory: sync)
    #expect(SyncStopping.load(directory: sync)?.pending?.deviceId == "pending")
    try SyncStopping.landed("pending", directory: sync)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending == nil)
    #expect(stopping.ghosts == ["ghost"])
  }

  @Test("A landed stop with no ghosts leaves no file behind")
  func landedAloneClears() throws {
    defer { scratch.remove() }
    try SyncStopping.record(pairing("pending"), directory: sync)
    try SyncStopping.landed("pending", directory: sync)
    #expect(!FileManager.default.fileExists(atPath: sync.appending(path: SyncStopping.file).path(percentEncoded: false)))
  }

  @Test("Ghost lists stay unique, valid and short")
  func ghostsAreBounded() {
    let ids = (0..<40).map { "id\($0)" } + ["id39", "", "a/b", String(repeating: "x", count: 65)]
    let kept = SyncStopping.unique(ids, excluding: "id0")
    #expect(kept.count == SyncStopping.mostGhosts)
    #expect(kept.last == "id39")
    #expect(!kept.contains("id0"))
  }

  @Test("A damaged or foreign stopping file is ignored")
  func damagedFileIsIgnored() throws {
    defer { scratch.remove() }
    try FileManager.default.createDirectory(at: sync, withIntermediateDirectories: true)
    let file = sync.appending(path: SyncStopping.file)
    try Data("{\"version\":2,\"ghosts\":[]}".utf8).write(to: file)
    #expect(SyncStopping.load(directory: sync) == nil)
    try Data("{\"version\":1,\"ghosts\":[\"ok\",\"../no\"],\"pending\":{\"version\":1,\"deviceId\":\"../x\",\"deviceName\":\"i\",\"folderBookmark\":\"AAAA\",\"folderName\":\"f\",\"folderIdentity\":\"\",\"chainSeen\":false,\"ghosts\":[]}}".utf8).write(to: file)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending == nil)
    #expect(stopping.ghosts == ["ok"])
  }
}
