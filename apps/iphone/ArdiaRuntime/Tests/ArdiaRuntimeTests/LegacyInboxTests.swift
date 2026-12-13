import ArdiaCoreKit
import ArdiaLibrary
import ArdiaShell
import ArdiaSystem
import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("Expo inbox handoff")
struct LegacyInboxTests {
  let scratch: Scratch

  init() throws {
    scratch = try Scratch()
  }

  static let inboxJSON = """
    {"v":2,"readUpTo":3,"applied":["k-done"],"entries":[\
    {"id":1,"received":[{"key":"k-done","url":"https://done.example","title":"Done","fromDevice":"Mac","fromDeviceId":"m1","sentAt":1,"profileSyncId":"p1"},\
    {"key":"k1","url":"https://one.example/a","title":"One","fromDevice":"Mac","fromDeviceId":"m1","sentAt":2,"profileSyncId":""}],"removals":[]},\
    {"id":3,"received":[],"removals":[{"profileSyncId":null,"urls":["https://gone.example/"],"includesUnassigned":false},\
    {"profileSyncId":"p1","urls":["https://b.example/","https://a.example/"],"includesUnassigned":true}]}]}
    """

  @Test func readsPendingTabsAndRemovalsAndSkipsAppliedEntries() throws {
    let inbox = try #require(LegacyPhoneInbox.parse(Data(Self.inboxJSON.utf8)))
    #expect(inbox.received.map(\.key) == ["k1"])
    #expect(inbox.received.first?.profileSyncId == "")
    #expect(inbox.removals.count == 2)
    #expect(inbox.removals[0].profileSyncId == nil)
    #expect(inbox.removals[1].urls == ["https://a.example/", "https://b.example/"])
    #expect(inbox.removals[1].includesUnassigned)
    #expect(inbox.digest == LegacyPhoneInbox.parse(Data(Self.inboxJSON.utf8))?.digest)
    #expect(inbox.removals[0].identity != inbox.removals[1].identity)
  }

  @Test func readsTheFirstFormat() {
    let list = #"[{"id":1,"received":[{"key":"k","url":"https://x.example","title":"","fromDevice":"Mac","fromDeviceId":"m","sentAt":5,"profileSyncId":"p"}],"removals":[]}]"#
    #expect(LegacyPhoneInbox.parse(Data(list.utf8))?.received.map(\.key) == ["k"])
    #expect(LegacyPhoneInbox.parse(Data("[]".utf8))?.received.isEmpty == true)
  }

  @Test(arguments: [
    "",
    "not json",
    #"{"v":2,"entries":["#,
    #"{"v":3,"applied":[],"readUpTo":0,"entries":[]}"#,
    #"{"applied":[],"readUpTo":0,"entries":[]}"#,
    #"{"v":2,"applied":[],"readUpTo":0}"#,
    #"{"v":2,"entries":[1]}"#,
    #"{"v":2,"entries":[],"applied":[false]}"#,
    #"[{"id":1,"received":[],"removals":[{"urls":[],"includesUnassigned":"bad"}]}]"#,
    #"{"v":2,"entries":[{"id":"x","received":[],"removals":[]}]}"#,
    #"{"v":2,"entries":[{"id":1,"received":[{"key":"broken"}],"removals":[]}]}"#,
    #"{"v":2,"entries":[{"id":1,"received":[],"removals":[{"profileSyncId":7,"urls":[]}]}]}"#,
    #"[{"id":1,"received":[],"removals":[{"profileSyncId":null}]}]"#,
    "42",
  ])
  func refusesInboxesItCannotFullyRead(_ text: String) {
    #expect(LegacyPhoneInbox.parse(Data(text.utf8)) == nil)
  }

  @Test func ledgerSurvivesARestartAndForgetsTheOldest() {
    let file = scratch.paths.inboxLedger
    var ledger = InboxLedger()
    ledger.remember((0..<(InboxLedger.memory + 5)).map { InboxLedger.tab("k\($0)") })
    ledger.finishedDigest = "abc"
    #expect(ledger.save(to: file))
    let loaded = InboxLedger.load(file)
    #expect(loaded == ledger)
    #expect(!loaded.contains(InboxLedger.tab("k0")))
    #expect(loaded.contains(InboxLedger.tab("k\(InboxLedger.memory + 4)")))
    #expect(loaded.finishedDigest == "abc")
  }

  static let replayJSON = """
    {"v":2,"readUpTo":1,"applied":[],"entries":[\
    {"id":1,"received":[{"key":"k1","url":"https://one.example/a","title":"One","fromDevice":"Mac","fromDeviceId":"m1","sentAt":2,"profileSyncId":""}],\
    "removals":[{"profileSyncId":null,"urls":["https://gone.example/"],"includesUnassigned":false}]}]}
    """

  final class NoticeLog {
    var batches: [[ReceivedTabNotice]] = []
  }

  @Test func oversizedInboxWithholdsVisitsUntilRemovalsCanReplay() async throws {
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    let inbox = Data(Self.replayJSON.utf8)
    try (inbox + Data(repeating: 0x20, count: LegacyPhoneInbox.largestFile)).write(to: file)
    try scratch.writeLegacy(Scratch.expoSchema(version: 4))
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.phase == .open)
    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    #expect(await sync.legacyInboxAllowsSync() == false)
    #expect(sync.isHeldByLegacyInbox)
    #expect(InboxLedger.load(scratch.paths.inboxLedger).finishedDigest == nil)
    try inbox.write(to: file)
    #expect(await sync.legacyInboxAllowsSync())
    #expect(!sync.isHeldByLegacyInbox)
    #expect(InboxLedger.load(scratch.paths.inboxLedger).finishedDigest == LegacyPhoneInbox.read(file)?.digest)
    await runtime.close()
  }

  @Test func aMalformedInboxStaysPendingUntilItIsRepaired() async throws {
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    let inbox = Data(Self.replayJSON.utf8)
    try inbox.prefix(inbox.count / 2).write(to: file)
    #expect(LegacyPhoneInbox.read(file) == nil)
    try scratch.writeLegacy(Scratch.expoSchema(version: 4))
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.phase == .open)
    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    #expect(await sync.legacyInboxAllowsSync() == false)
    #expect(sync.isHeldByLegacyInbox)
    #expect(InboxLedger.load(scratch.paths.inboxLedger).finishedDigest == nil)
    try inbox.write(to: file)
    #expect(await sync.legacyInboxAllowsSync())
    #expect(!sync.isHeldByLegacyInbox)
    #expect(InboxLedger.load(scratch.paths.inboxLedger).finishedDigest == LegacyPhoneInbox.read(file)?.digest)
    #expect(InboxLedger.load(scratch.paths.inboxLedger).finishedDigest != nil)
    await runtime.close()
  }

  @Test func failedLedgerWritesKeepLaterVisitsAcrossRestart() async throws {
    let url = "https://gone.example/"
    let now = Date().unixMilliseconds
    try scratch.writeLegacy(
      Scratch.expoSchema(version: 4) + [
        "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://gone.example/', 'Old', \(now - 60_000), 'typed')"
      ])
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(Self.replayJSON.utf8).write(to: file)
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.phase == .open)
    let blocked = scratch.root.appending(path: "Unavailable")
    try Data([0]).write(to: blocked)
    let paths = CorePaths(
      data: scratch.paths.data, sync: blocked, appGroupSystem: scratch.paths.appGroupSystem, legacyExpo: scratch.paths.legacyExpo)
    let ledger = paths.inboxLedger
    let sync = SyncCoordinator(runtime: runtime, paths: paths, deviceName: "iPhone")
    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    #expect(try await library.history(query: "").map(\.url) == [url])
    await sync.start()
    #expect(try await library.history(query: "").isEmpty)
    let tab = try #require(runtime.tabsSnapshot().tabs.first)
    _ = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: tab.id, navigationId: 1, url: url, title: "Later", faviconUrl: nil, transition: .link,
        canGoBack: false, canGoForward: false, committedMs: now))
    #expect(await sync.cycleNow() == false)
    #expect(try await library.history(query: "").map(\.url) == [url])
    try await runtime.checkpoint()
    await runtime.close()

    let (again, reopened) = await scratch.openRuntime()
    #expect(reopened.phase == .open)
    let relaunched = SyncCoordinator(runtime: again, paths: paths, deviceName: "iPhone")
    let reopenedLibrary = LiveLibrarySource(runtime: again, downloadsDirectory: nil, actions: .none)
    await relaunched.start()
    #expect(try await reopenedLibrary.history(query: "").map(\.url) == [url])
    #expect(InboxLedger.load(ledger).finishedDigest == nil)
    try FileManager.default.removeItem(at: blocked)
    #expect(await relaunched.cycleNow() == false)
    #expect(InboxLedger.load(ledger).finishedDigest == LegacyPhoneInbox.read(file)?.digest)
    #expect(try await reopenedLibrary.history(query: "").map(\.url) == [url])
    let next = Self.replayJSON.replacingOccurrences(of: #""id":1"#, with: #""id":2"#)
    try Data(next.utf8).write(to: file)
    let later = SyncCoordinator(runtime: again, paths: paths, deviceName: "iPhone")
    await later.start()
    #expect(try await reopenedLibrary.history(query: "").isEmpty)
    await again.close()
  }

  @Test func partialRemovalLedgerResumesOnlyUnfinishedWork() async throws {
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    let data = Data("""
      [{"id":1,"received":[],"removals":[{"urls":["https://gone.example/"]}]},
       {"id":2,"received":[],"removals":[{"urls":["https://pending.example/"]}]}]
      """.utf8)
    try data.write(to: file)
    let inbox = try #require(LegacyPhoneInbox.read(file))
    let first = try #require(inbox.removals.first)
    let old = InboxLedger.removal(first.legacyIdentity)
    #expect(InboxLedger(handled: [old]).save(to: scratch.paths.inboxLedger))
    let now = Date().unixMilliseconds
    try scratch.writeLegacy(
      Scratch.expoSchema(version: 4) + [
        "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://gone.example/', 'Revisit', \(now), 'typed')",
        "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://pending.example/', 'Old', \(now - 60000), 'typed')"
      ])
    let (runtime, _) = await scratch.openRuntime()
    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    #expect(try await library.history(query: "").count == 2)
    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    await sync.start()
    #expect(await sync.replayLegacyInbox())
    let upgraded = InboxLedger.load(scratch.paths.inboxLedger)
    #expect(upgraded.finishedDigest == inbox.digest)
    #expect(!upgraded.contains(old))
    for removal in inbox.removals {
      #expect(upgraded.contains(InboxLedger.removal(removal.identity)))
    }
    #expect(try await library.history(query: "").map(\.url) == ["https://gone.example/"])
    await runtime.close()
  }

  @Test(arguments: ["unchanged", "replacement", "metadata"])
  func oldRemovalReceiptsRequireACompletedMatchingSnapshot(scenario: String) async throws {
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(Self.replayJSON.utf8).write(to: file)
    let inbox = try #require(LegacyPhoneInbox.read(file))
    let removal = try #require(inbox.removals.first)
    let old = InboxLedger.removal(removal.legacyIdentity)
    let ledger = InboxLedger(handled: [old], finishedDigest: inbox.digest)
    #expect(ledger.save(to: scratch.paths.inboxLedger))
    if scenario == "replacement" {
      let next = Self.replayJSON.replacingOccurrences(of: #""id":1"#, with: #""id":2"#)
      try Data(next.utf8).write(to: file)
    } else if scenario == "metadata" {
      let next = Self.replayJSON.replacingOccurrences(of: #""readUpTo":1"#, with: #""readUpTo":0"#)
      try Data(next.utf8).write(to: file)
    }
    try scratch.writeLegacy(
      Scratch.expoSchema(version: 4) + [
        "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://gone.example/', 'Revisit', \(Date().unixMilliseconds), 'typed')"
      ])
    let (runtime, _) = await scratch.openRuntime()
    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    #expect(try await library.history(query: "").map(\.url) == ["https://gone.example/"])
    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    await sync.start()
    let upgraded = InboxLedger.load(scratch.paths.inboxLedger)
    if scenario == "unchanged" {
      #expect(await sync.replayLegacyInbox())
      #expect(!upgraded.contains(old))
      #expect(upgraded.contains(InboxLedger.removal(removal.identity)))
    } else {
      #expect(await sync.replayLegacyInbox() == false)
      #expect(upgraded == ledger)
    }
    #expect(try await library.history(query: "").map(\.url) == ["https://gone.example/"])
    await runtime.close()
  }

  @Test func aPendingStopWaitsForTheInboxAndPreservesTheJournal() async throws {
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data("[".utf8).write(to: file)
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.phase == .open)
    let directory = scratch.paths.sync
    let stopped = SyncPairing(
      deviceId: try syncNewDeviceId(), deviceName: "iPhone", folderBookmark: Data([0]), folderName: "Test", folderIdentity: "test")
    try SyncStopping.record(stopped, directory: directory)
    let store = ProtectedLocalStore(directory: directory)
    let journal = Data([1, 2, 3])
    try store.write(file: .journal, bytes: journal)
    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    #expect(await sync.cycleNow() == false)
    #expect(sync.isHeldByLegacyInbox)
    try Data("[]".utf8).write(to: file)
    #expect(await sync.cycleNow() == false)
    #expect(!sync.isHeldByLegacyInbox)
    #expect(SyncStopping.load(directory: directory)?.pending == stopped)
    #expect(try store.read(file: .journal) == journal)
    await runtime.close()
  }

  @Test func anUnpairedPhoneReplaysTheExpoInboxOnceAfterTheBrowsingImport() async throws {
    let recent = Date().unixMilliseconds - 60_000
    try scratch.writeLegacy(
      Scratch.expoSchema(version: 4) + [
        "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://gone.example/', 'Gone', \(recent), 'typed')",
        "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://kept.example/', 'Kept', \(recent + 1), 'typed')",
      ])
    let file = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(Self.replayJSON.utf8).write(to: file)
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.phase == .open)
    let log = NoticeLog()

    let sync = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    sync.onReceivedTabs = { log.batches.append($0) }
    await sync.start()
    #expect(!sync.isEnabled)
    #expect(await sync.cycleNow() == false)

    let relaunched = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    relaunched.onReceivedTabs = { log.batches.append($0) }
    await relaunched.start()

    #expect(log.batches.map { $0.map(\.title) } == [["One"]])
    #expect(runtime.tabsSnapshot().tabs.count { $0.url.hasPrefix("https://one.example/") } == 1)
    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    #expect(try await library.history(query: "").map(\.url) == ["https://kept.example/"])
    #expect(InboxLedger.load(scratch.paths.inboxLedger).finishedDigest == LegacyPhoneInbox.read(file)?.digest)
    await runtime.close()
  }

  func writeShare(_ id: UUID, _ body: String, in system: URL) throws {
    let inbox = system.appending(path: "Inbox", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
    try Data(body.utf8).write(to: inbox.appending(path: id.uuidString + ".json"))
  }

  func share(_ id: UUID, action: String, created: Date, extra: String = "") -> String {
    #"{"id":"\#(id.uuidString)","action":\#(action),"url":"https:\/\/share.example\/\#(id.uuidString.prefix(4))","title":"Shared","created":\#(created.timeIntervalSinceReferenceDate)\#(extra)}"#
  }

  @Test func handsPendingSharesToTheNativeOutboxOnce() throws {
    let system = try #require(scratch.paths.appGroupSystem)
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let open = UUID(), add = UUID(), send = UUID(), submitted = UUID(), consumed = UUID(), stale = UUID(), rejected = UUID()
    let recent = now.addingTimeInterval(-60)
    try writeShare(open, share(open, action: #"{"open":{}}"#, created: recent), in: system)
    try writeShare(add, share(add, action: #"{"add":{}}"#, created: recent, extra: #","spaceId":"s1""#), in: system)
    let mac = #"{"send":{"to":{"id":"m1","name":"Mac","kind":"mac"}}}"#
    try writeShare(send, share(send, action: mac, created: recent, extra: #","failure":"notSent""#), in: system)
    try writeShare(submitted, share(submitted, action: mac, created: recent, extra: #","submitted":true"#), in: system)
    try writeShare(consumed, share(consumed, action: #"{"open":{}}"#, created: recent), in: system)
    try writeShare(stale, share(stale, action: #"{"add":{}}"#, created: now.addingTimeInterval(-8 * 24 * 3600)), in: system)
    try writeShare(rejected, share(rejected, action: mac, created: recent, extra: #","failure":"unsupported""#), in: system)
    let consumedFolder = system.appending(path: "ConsumedOpens", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: consumedFolder, withIntermediateDirectories: true)
    try Data().write(to: consumedFolder.appending(path: consumed.uuidString))
    let inboxBefore = try FileManager.default.contentsOfDirectory(atPath: system.appending(path: "Inbox").path(percentEncoded: false)).sorted()

    let ledger = scratch.paths.legacySharesLedger
    #expect(LegacyShareInbox.handOff(system: system, ledgerFile: ledger, now: now) == 4)
    #expect(LegacyShareInbox.handOff(system: system, ledgerFile: ledger, now: now) == 0)
    try FileManager.default.removeItem(at: ledger)
    #expect(LegacyShareInbox.handOff(system: system, ledgerFile: ledger, now: now) == 0)

    let outbox = system.appending(path: "Outbox", directoryHint: .isDirectory)
    let names = try FileManager.default.contentsOfDirectory(atPath: outbox.path(percentEncoded: false)).sorted()
    let millis = String(format: "%013lld", Int64(recent.timeIntervalSince1970 * 1000))
    #expect(Set(names) == Set([open, add, send, submitted].map { "\(millis)-\($0.uuidString.lowercased()).json" }))
    let addEnvelope = try JSONSerialization.jsonObject(with: Data(contentsOf: outbox.appending(path: "\(millis)-\(add.uuidString.lowercased()).json"))) as? [String: Any]
    #expect(addEnvelope?["kind"] as? String == "addTab")
    #expect(addEnvelope?["spaceId"] as? String == "s1")
    let sendEnvelope = try JSONSerialization.jsonObject(with: Data(contentsOf: outbox.appending(path: "\(millis)-\(send.uuidString.lowercased()).json"))) as? [String: Any]
    #expect(sendEnvelope?["deviceId"] as? String == "m1")
    #expect(sendEnvelope?["sendKey"] as? String == send.uuidString.lowercased())
    #expect(addEnvelope?["sendKey"] == nil)
    #expect(try FileManager.default.contentsOfDirectory(atPath: system.appending(path: "Inbox").path(percentEncoded: false)).sorted() == inboxBefore)
  }

  @Test func aSendTheExpoAppRoutedOrSubmittedKeepsItsWireKeyCreationAndRoute() throws {
    let system = try #require(scratch.paths.appGroupSystem)
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let routed = UUID(), submitted = UUID()
    let created = now.addingTimeInterval(-90)
    let mac = #"{"send":{"to":{"id":"m1","name":"Mac","kind":"mac"}}}"#
    try writeShare(routed, share(routed, action: mac, created: created, extra: #","spaceId":"s1","submittedSpaceId":"s2""#), in: system)
    try writeShare(submitted, share(submitted, action: mac, created: created, extra: #","spaceId":"s1","submitted":true,"submittedSpaceId":"s3""#), in: system)

    #expect(LegacyShareInbox.handOff(system: system, ledgerFile: scratch.paths.legacySharesLedger, now: now) == 2)

    let outbox = system.appending(path: "Outbox", directoryHint: .isDirectory)
    let millis = Int64((created.timeIntervalSince1970 * 1000).rounded())
    for (id, route) in [(routed, "s2"), (submitted, "s3")] {
      let wire = id.uuidString.lowercased()
      let name = String(format: "%013lld", millis) + "-" + wire
      let envelope = try JSONSerialization.jsonObject(with: Data(contentsOf: outbox.appending(path: name + ".json"))) as? [String: Any]
      #expect(envelope?["id"] as? String == name)
      #expect(envelope?["kind"] as? String == "sendToMac")
      #expect(envelope?["sendKey"] as? String == wire)
      #expect((envelope?["createdMs"] as? NSNumber)?.int64Value == millis)
      #expect(envelope?["spaceId"] as? String == route)
      #expect(envelope?["deviceId"] as? String == "m1")
    }
  }

  @Test func theOutboxNameStaysPutWhenTheClockRunsBehindTheShare() throws {
    let system = try #require(scratch.paths.appGroupSystem)
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let ahead = UUID()
    try writeShare(ahead, share(ahead, action: #"{"open":{}}"#, created: now.addingTimeInterval(3_600)), in: system)
    #expect(LegacyShareInbox.handOff(system: system, ledgerFile: scratch.paths.legacySharesLedger, now: now) == 1)
    try FileManager.default.removeItem(at: scratch.paths.legacySharesLedger)
    #expect(LegacyShareInbox.handOff(system: system, ledgerFile: scratch.paths.legacySharesLedger, now: now.addingTimeInterval(60)) == 0)
    let outbox = system.appending(path: "Outbox", directoryHint: .isDirectory)
    #expect(try FileManager.default.contentsOfDirectory(atPath: outbox.path(percentEncoded: false)).count == 1)
  }

  @Test func convertedSharesOpenAsTabsThroughTheCore() async throws {
    let system = try #require(scratch.paths.appGroupSystem)
    let add = UUID()
    try writeShare(add, share(add, action: #"{"add":{}}"#, created: .now.addingTimeInterval(-5)), in: system)
    let (runtime, report) = await scratch.openRuntime(importsLegacy: false)
    #expect(report.phase == .open)
    runtime.setLegacyShares(system: system, ledger: scratch.paths.legacySharesLedger)
    #expect(try await runtime.ingestOutboxReport().applied == 1)
    #expect(try await runtime.ingestOutboxReport().applied == 0)
    let opened = runtime.tabsSnapshot().tabs.filter { $0.url.hasPrefix("https://share.example/") }
    #expect(opened.count == 1)
  }
}
