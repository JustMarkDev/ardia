import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("Expo sync pairing migration")
struct LegacySyncPairingTests {
  static let deviceId = "q3vbn7ylhmd4c2xkp6tzw5rf4a"
  static let retiringId = "a4fr5wzt6pkx2c4dmhly7nbv3q"

  let scratch: Scratch
  let sync: URL
  let picked: URL

  init() throws {
    scratch = try Scratch()
    sync = scratch.paths.sync
    picked = scratch.root.appending(path: "iCloud", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: picked.appending(path: "Ardia Sync", directoryHint: .isDirectory), withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: sync, withIntermediateDirectories: true)
  }

  func expoMeta(enabled: Bool = true, subfolder: String? = "Ardia Sync", retiring: String? = nil, outOfSync: Bool = false) throws -> String {
    let bookmark = try picked.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil).base64EncodedString()
    let subfolderField = subfolder.map { "\"subfolder\":\"\($0)\"," } ?? ""
    let retiringField = retiring.map { ",\"retiringDeviceId\":\"\($0)\"" } ?? ""
    return """
      {"deviceId":"\(Self.deviceId)","deviceName":"Luke’s iPhone","folder":{"bookmark":"\(bookmark)",\(subfolderField)"name":"Ardia Sync"},\
      "enabled":\(enabled),"setupAt":786543210.123,"lastSyncedAt":786549999.5,"selectedProfileId":"p1","outOfSync":\(outOfSync),\
      "visitsSyncedThrough":786540000,"chainSeen":true,"loginsAwaitFolderRead":false\(retiringField)}
      """
  }

  func writeExpo(_ json: String) throws {
    try Data(json.utf8).write(to: sync.appending(path: LegacySyncPairing.expoFile))
  }

  func migrate(_ entropy: @escaping (String) throws(KeychainProblem) -> Data) -> LegacySyncPairing.Outcome {
    LegacySyncPairing.migrate(directory: sync, defaultDeviceName: "iPhone", readEntropy: entropy)
  }

  @Test("A paired Expo install keeps its device id, folder and chain state")
  func migratesPairing() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(retiring: Self.retiringId))
    var asked: [String] = []
    let outcome = migrate { id throws(KeychainProblem) in
      asked.append(id)
      return Data(repeating: 7, count: 32)
    }
    guard case .migrated(let pairing) = outcome else {
      Issue.record("expected a migrated pairing, got \(outcome)")
      return
    }
    #expect(asked == [Self.deviceId])
    #expect(pairing.deviceId == Self.deviceId)
    #expect(pairing.deviceName == "Luke’s iPhone")
    #expect(pairing.chainSeen)
    #expect(pairing.folderSubfolder == "Ardia Sync")
    #expect(pairing.folderName == "Ardia Sync")
    #expect(pairing.ghosts == [Self.retiringId])
    #expect(pairing.folderIdentity == LegacySyncPairing.expoIdentity(scope: picked, subfolder: "Ardia Sync"))
    #expect(pairing.folderIdentity.hasSuffix("/Ardia%20Sync/"))
    #expect(SyncPairingStore(directory: sync).load() == pairing)
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .nothing)
  }

  @Test("sync.json stays where the Expo app left it, byte for byte, whatever the outcome", arguments: ["migrated", "lost", "later", "off"])
  func expoFileIsNeverTouched(outcome: String) throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(enabled: outcome != "off", retiring: Self.retiringId))
    let file = sync.appending(path: LegacySyncPairing.expoFile)
    let before = try ExpoFileState(file)
    for _ in 0..<2 {
      _ = migrate { _ throws(KeychainProblem) in
        switch outcome {
        case "lost": throw .missing
        case "later": throw .unavailable
        default: return Data(repeating: 1, count: 32)
        }
      }
      #expect(try ExpoFileState(file) == before)
    }
  }

  @Test("A sync.json the Expo app wrote again after a reinstall is carried over again")
  func rewrittenExpoFileMigratesAgain() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta())
    #expect(migrate { _ throws(KeychainProblem) in throw .missing } == .lost(retiring: [Self.deviceId]))
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .nothing)
    try writeExpo(try expoMeta(retiring: Self.retiringId))
    guard case .migrated = migrate({ _ throws(KeychainProblem) in Data(count: 32) }) else {
      Issue.record("expected the new Expo pairing to migrate")
      return
    }
  }

  @Test("A picked folder that already holds the chains has no subfolder")
  func pickedFolderIsTheSyncFolder() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(subfolder: nil))
    guard case .migrated(let pairing) = migrate({ _ throws(KeychainProblem) in Data(count: 32) }) else {
      Issue.record("expected a migrated pairing")
      return
    }
    #expect(pairing.folderSubfolder == nil)
    #expect(pairing.folderIdentity == picked.resolvingSymlinksInPath().standardizedFileURL.absoluteString)
  }

  @Test("A locked Keychain leaves everything for the next launch")
  func lockedKeychainWaits() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta())
    #expect(migrate { _ throws(KeychainProblem) in throw .unavailable } == .later)
    #expect(FileManager.default.fileExists(atPath: sync.appending(path: LegacySyncPairing.expoFile).path(percentEncoded: false)))
    #expect(SyncPairingStore(directory: sync).load() == nil)
    #expect(LegacySyncPairing.retiring(directory: sync).isEmpty)
  }

  @Test("A missing sync key never re-pairs and queues the old device to be retired")
  func missingKeyIsLost() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(retiring: Self.retiringId))
    #expect(migrate { _ throws(KeychainProblem) in throw .missing } == .lost(retiring: [Self.deviceId, Self.retiringId]))
    #expect(SyncPairingStore(directory: sync).load() == nil)
    #expect(LegacySyncPairing.retiring(directory: sync) == [Self.deviceId, Self.retiringId])
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .nothing)
    LegacySyncPairing.clearRetiring(directory: sync)
    #expect(LegacySyncPairing.retiring(directory: sync).isEmpty)
  }

  @Test("A key of the wrong size or an unknown subfolder cannot be trusted")
  func badPiecesAreLost() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta())
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 16) } == .lost(retiring: [Self.deviceId]))
    try writeExpo(try expoMeta(subfolder: "../Elsewhere"))
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .lost(retiring: [Self.deviceId]))
  }

  @Test("Sync that was off in the Expo app, or a damaged file, migrates nothing", arguments: ["off", "garbage", "badId"])
  func nothingToMigrate(kind: String) throws {
    defer { scratch.remove() }
    switch kind {
    case "off": try writeExpo(try expoMeta(enabled: false))
    case "badId": try writeExpo(try expoMeta().replacingOccurrences(of: Self.deviceId, with: "../../etc"))
    default: try writeExpo("{\"deviceId\":")
    }
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .nothing)
    #expect(SyncPairingStore(directory: sync).load() == nil)
  }

  @Test("A pairing.json written before subfolders existed still loads")
  func oldPairingLoads() throws {
    defer { scratch.remove() }
    let json = """
      {"version":1,"deviceId":"\(Self.deviceId)","deviceName":"iPhone","folderBookmark":"AAAA","folderName":"Ardia Sync",\
      "folderIdentity":"abc","chainSeen":false,"ghosts":[]}
      """
    try Data(json.utf8).write(to: sync.appending(path: "pairing.json"))
    let pairing = try #require(SyncPairingStore(directory: sync).load())
    #expect(pairing.folderSubfolder == nil)
    #expect(pairing.expoSeen == nil)
    #expect(!LegacySyncPairing.expoChanged(since: pairing.expoSeen, directory: sync))
  }

  @Test("An Expo install that a Mac reset left out of sync never resumes its old device")
  func outOfSyncIsLost() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(retiring: Self.retiringId, outOfSync: true))
    var asked: [String] = []
    let outcome = migrate { id throws(KeychainProblem) in
      asked.append(id)
      return Data(repeating: 7, count: 32)
    }
    #expect(outcome == .lost(retiring: [Self.deviceId, Self.retiringId]))
    #expect(asked.isEmpty)
    #expect(SyncPairingStore(directory: sync).load() == nil)
  }

  @Test("A stop the Expo app never finished is carried over so the device still retires")
  func unfinishedExpoStopCarriesOver() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(enabled: false, retiring: Self.retiringId))
    var asked: [String] = []
    let outcome = migrate { id throws(KeychainProblem) in
      asked.append(id)
      return Data(repeating: 7, count: 32)
    }
    guard case .stopping(let stopped) = outcome else {
      Issue.record("expected a pending stop, got \(outcome)")
      return
    }
    #expect(asked.isEmpty)
    #expect(stopped.deviceId == Self.retiringId)
    #expect(stopped.folderSubfolder == "Ardia Sync")
    #expect(SyncStopping.load(directory: sync)?.pending == stopped)
    #expect(SyncPairingStore(directory: sync).load() == nil)
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .nothing)
  }

  @Test("Sync the Expo app turned off cleanly leaves nothing to retire")
  func cleanExpoStopLeavesNothing() throws {
    defer { scratch.remove() }
    try writeExpo(try expoMeta(enabled: false))
    #expect(migrate { _ throws(KeychainProblem) in Data(count: 32) } == .nothing)
    #expect(SyncStopping.load(directory: sync) == nil)
  }

  @Test("A pairing notices when the Expo app rewrote sync.json after a rollback")
  func expoRewriteIsNoticed() throws {
    defer { scratch.remove() }
    #expect(LegacySyncPairing.expoStamp(directory: sync) == "")
    #expect(!LegacySyncPairing.expoChanged(since: "", directory: sync))
    try writeExpo(try expoMeta())
    #expect(LegacySyncPairing.expoChanged(since: "", directory: sync))
    guard case .migrated(let pairing) = migrate({ _ throws(KeychainProblem) in Data(count: 32) }) else {
      Issue.record("expected a migrated pairing")
      return
    }
    #expect(pairing.expoSeen == LegacySyncPairing.expoStamp(directory: sync))
    #expect(!LegacySyncPairing.expoChanged(since: pairing.expoSeen, directory: sync))
    try writeExpo(try expoMeta(enabled: false))
    #expect(LegacySyncPairing.expoChanged(since: pairing.expoSeen, directory: sync))
    #expect(!LegacySyncPairing.expoChanged(since: nil, directory: sync))
    try FileManager.default.removeItem(at: sync.appending(path: LegacySyncPairing.expoFile))
    #expect(!LegacySyncPairing.expoChanged(since: pairing.expoSeen, directory: sync))
  }

  @Test("Expo device ownership is preserved while sync.json references the device or is unreadable")
  func expoReferencesDevice() throws {
    defer { scratch.remove() }
    #expect(!LegacySyncPairing.expoReferences(Self.deviceId, directory: sync))
    try writeExpo(try expoMeta(retiring: Self.retiringId))
    #expect(LegacySyncPairing.expoReferences(Self.deviceId, directory: sync))
    #expect(LegacySyncPairing.expoReferences(Self.retiringId, directory: sync))
    #expect(!LegacySyncPairing.expoReferences("other-device", directory: sync))
    try writeExpo("{\"deviceId\":")
    #expect(LegacySyncPairing.expoReferences("other-device", directory: sync))
  }
}

struct ExpoFileState: Equatable {
  let bytes: Data
  let inode: UInt64
  let modified: Date

  init(_ file: URL) throws {
    let attributes = try FileManager.default.attributesOfItem(atPath: file.path(percentEncoded: false))
    bytes = try Data(contentsOf: file)
    inode = (attributes[.systemFileNumber] as? NSNumber)?.uint64Value ?? 0
    modified = (attributes[.modificationDate] as? Date) ?? .distantPast
  }
}
