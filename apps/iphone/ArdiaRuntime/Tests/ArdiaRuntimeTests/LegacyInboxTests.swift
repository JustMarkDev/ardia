import ArdiaShell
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
    {"id":2,"received":[{"key":"broken"}],"removals":[]},\
    {"id":3,"received":[],"removals":[{"profileSyncId":null,"urls":["https://gone.example/"],"includesUnassigned":false},\
    {"profileSyncId":"p1","urls":["https://b.example/","https://a.example/"],"includesUnassigned":true}]}]}
    """

  @Test func readsPendingTabsAndRemovalsAndSkipsAppliedAndBrokenEntries() {
    let inbox = LegacyPhoneInbox.parse(Data(Self.inboxJSON.utf8))
    #expect(inbox.received.map(\.key) == ["k1"])
    #expect(inbox.received.first?.profileSyncId == "")
    #expect(inbox.removals.count == 2)
    #expect(inbox.removals[0].profileSyncId == nil)
    #expect(inbox.removals[1].urls == ["https://a.example/", "https://b.example/"])
    #expect(inbox.removals[1].includesUnassigned)
    #expect(inbox.digest == LegacyPhoneInbox.parse(Data(Self.inboxJSON.utf8)).digest)
    #expect(inbox.removals[0].identity != inbox.removals[1].identity)
  }

  @Test func readsTheFirstFormatAndToleratesGarbage() {
    let list = #"[{"id":1,"received":[{"key":"k","url":"https://x.example","title":"","fromDevice":"Mac","fromDeviceId":"m","sentAt":5,"profileSyncId":"p"}],"removals":[]}]"#
    #expect(LegacyPhoneInbox.parse(Data(list.utf8)).received.map(\.key) == ["k"])
    let garbage = LegacyPhoneInbox.parse(Data("not json".utf8))
    #expect(garbage.received.isEmpty && garbage.removals.isEmpty && !garbage.digest.isEmpty)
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
