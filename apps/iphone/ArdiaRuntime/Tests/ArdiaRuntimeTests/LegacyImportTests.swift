import ArdiaCoreKit
import ArdiaLibrary
@testable import ArdiaRuntime
import ArdiaShell
import Foundation
import Testing

@Suite("One-time Expo browser.db import")
struct LegacyImportTests {
  @Test("No Expo database means nothing to import")
  func missing() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.legacy == .nothingToImport)
    await runtime.close()
  }

  @Test("A repaired database can be imported after an unreadable launch")
  func corrupt() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    try scratch.writeLegacyBytes(Data("this is not a database at all, just text".utf8) + Data(repeating: 0xA5, count: 4096))
    let (runtime, report) = await scratch.openRuntime()
    #expect(report.legacy == .unreadable)
    #expect(runtime.tabsSnapshot().tabs.isEmpty)
    await runtime.close()
    try scratch.writeLegacyBytes(Data())
    try scratch.writeLegacy([
      "PRAGMA user_version = 4",
      "CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT)",
      "INSERT INTO preferences VALUES ('tabs.autoArchiveInterval', 'day')",
    ])
    let (again, second) = await scratch.openRuntime()
    #expect(second.legacy == .imported(tabs: 0, visits: 0, settings: 1))
    await again.close()
    #expect(FileManager.default.fileExists(atPath: scratch.paths.legacyExpoDatabase.path(percentEncoded: false)))
  }

  @Test("A partial database imports the tables it has")
  func partial() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    try scratch.writeLegacy([
      "PRAGMA user_version = 2",
      "CREATE TABLE visits (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visitedAt INTEGER, profileSyncId TEXT, transition TEXT)",
      "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://example.com/', 'Example', \(Date().unixMilliseconds - 60_000), 'typed')",
      "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('javascript:alert(1)', 'Bad', 1, 'typed')",
      "CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT)",
      "INSERT INTO preferences VALUES ('tabs.autoArchiveInterval', 'day')",
    ])
    let (runtime, report) = await scratch.openRuntime()
    guard case .imported(_, let visits, let settings) = report.legacy else {
      Issue.record("expected an import, got \(report.legacy)")
      await runtime.close()
      return
    }
    #expect(visits == 1)
    #expect(settings == 1)
    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    #expect(try await library.history(query: "").map(\.url) == ["https://example.com/"])
    #expect(library.archiveInterval() == .day)
    await runtime.close()
  }

  @Test("The Expo browser.db and its WAL and SHM stay byte for byte where they were through imports, relaunches and a damaged-store reset")
  func expoFamilyIsNeverTouched() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let recent = Date().unixMilliseconds - 60_000
    try scratch.writeLegacyWithLiveWAL([
      "PRAGMA user_version = 2",
      "CREATE TABLE visits (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visitedAt INTEGER, profileSyncId TEXT, transition TEXT)",
      "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://example.com/', 'Example', \(recent), 'typed')",
      "INSERT INTO visits (url, title, visitedAt, transition) VALUES ('https://example.org/', 'Only in the WAL', \(recent + 1), 'link')",
    ])
    let folder = scratch.paths.legacyExpoDatabase.deletingLastPathComponent()
    let listing = try FileManager.default.contentsOfDirectory(atPath: folder.path(percentEncoded: false)).sorted()
    #expect(listing == ["browser.db", "browser.db-shm", "browser.db-wal"])
    let before = try scratch.legacyFamily.map(ExpoFileState.init)
    func expectUntouched() throws {
      #expect(try scratch.legacyFamily.map(ExpoFileState.init) == before)
      #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path(percentEncoded: false)).sorted() == listing)
    }

    let (runtime, report) = await scratch.openRuntime()
    guard case .imported(_, let visits, _) = report.legacy else {
      Issue.record("expected an import, got \(report.legacy)")
      await runtime.close()
      return
    }
    #expect(visits == 2)
    await runtime.close()
    try expectUntouched()

    let (again, second) = await scratch.openRuntime()
    #expect(second.legacy == .alreadyImported)
    await again.close()
    try expectUntouched()

    let store = scratch.paths.data.appending(path: "browser.sqlite")
    try (Data("damaged".utf8) + Data(repeating: 0x5A, count: 8192)).write(to: store)
    for suffix in ["-wal", "-shm"] { try? FileManager.default.removeItem(at: scratch.paths.data.appending(path: "browser.sqlite" + suffix)) }
    let (recovered, third) = await scratch.openRuntime()
    #expect(third.phase == .open)
    #expect(third.legacy == .alreadyImported)
    await recovered.close()
    let setAside = try FileManager.default.contentsOfDirectory(atPath: scratch.paths.data.path(percentEncoded: false)).filter { $0.contains(".damaged-") }
    #expect(!setAside.isEmpty)
    try expectUntouched()
  }

  @Test("A second launch reports the import as already done")
  func alreadyImported() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    try scratch.writeLegacy([
      "PRAGMA user_version = 2",
      "CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT)",
      "INSERT INTO preferences VALUES ('browsing.searchSuggestions', 'false')",
    ])
    let (runtime, report) = await scratch.openRuntime()
    if case .imported = report.legacy {} else { Issue.record("expected an import, got \(report.legacy)") }
    await runtime.close()
    let (again, second) = await scratch.openRuntime()
    #expect(second.legacy == .alreadyImported)
    #expect(again.omnibox?.remoteSuggestionsEnabled == false)
    await again.close()
  }

  @Test("A current Expo profile imports before the client appears, and shares it already handled never come back")
  func currentSchemaWithReceipts() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let closed = "0B1C6E0A-7C55-4E4B-9C8F-1D7A1E0F3A11"
    let pending = "9A8B7C6D-5E4F-4031-A2B3-C4D5E6F70812"
    try scratch.writeLegacy(
      Scratch.expoSchema(version: 4) + [
        "INSERT INTO tabs (id, url, title, created, lastActive, position, origin) VALUES ('T1', 'https://kept.example/', 'Kept', 1, 2, 1.0, 'typed')",
        "INSERT INTO tabs (id, url, title, created, lastActive, position, origin, receivedKey) VALUES ('T2', 'https://closed.example/', 'Closed', 1, 2, 2.0, 'share', 'share-\(closed)')",
        "DELETE FROM tabs WHERE id = 'T2'",
      ])
    try scratch.writeExpoInboxAdd(id: closed, url: "https://closed.example/", title: "Closed")
    try scratch.writeExpoInboxAdd(id: pending, url: "https://pending.example/", title: "Pending")
    let runtime = CoreRuntime(flushDelay: .milliseconds(5), rulesCacheFile: scratch.rulesCache)
    #expect(!runtime.legacyImportSettled)
    async let firstSeen = runtime.openedClient()
    let report = await runtime.open(paths: scratch.paths)
    let client = await firstSeen
    #expect(client?.tabs.snapshot().open.map(\.url) == ["https://kept.example/"])
    #expect(runtime.legacyImportSettled)
    guard case .imported(let tabs, _, _) = report.legacy else {
      Issue.record("expected an import, got \(report.legacy)")
      await runtime.close()
      return
    }
    #expect(tabs == 1)
    #expect(LegacyExpoShares.settled(in: scratch.paths.data) == [try #require(UUID(uuidString: closed))])
    runtime.setLegacyShares(system: scratch.paths.appGroupSystem, ledger: scratch.paths.legacySharesLedger)
    _ = try await runtime.ingestOutboxReport()
    #expect(Set(runtime.tabsSnapshot().tabs.map(\.url)) == ["https://kept.example/", "https://pending.example/"])
    await runtime.close()
  }

  @Test("A database an older Expo build left in Documents imports without being moved")
  func documentsLocation() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let file = scratch.paths.legacyExpo.filesVisibleDatabase
    try scratch.writeLegacy(
      Scratch.expoSchema(version: 1) + [
        "INSERT INTO tabs (id, url, title, created, lastActive, position, origin) VALUES ('T1', 'https://documents.example/', 'Old', 1, 2, 1.0, 'typed')"
      ], at: file)
    let before = try Data(contentsOf: file)
    let (runtime, report) = await scratch.openRuntime()
    guard case .imported(let tabs, _, _) = report.legacy else {
      Issue.record("expected an import, got \(report.legacy)")
      await runtime.close()
      return
    }
    #expect(tabs == 1)
    #expect(runtime.tabsSnapshot().tabs.map(\.url) == ["https://documents.example/"])
    #expect(try Data(contentsOf: file) == before)
    await runtime.close()
  }

  @Test("The moved database wins over an older copy in Documents, and an interrupted move still imports")
  func locationPrecedence() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let location = scratch.paths.legacyExpo
    #expect(location.database() == nil)
    try scratch.writeLegacy(Scratch.expoSchema(version: 4), at: location.filesVisibleDatabase)
    #expect(location.database()?.standardizedFileURL == location.filesVisibleDatabase.standardizedFileURL)
    let migrating = location.migratingFolder.appending(path: LegacyExpoLocation.fileName)
    try scratch.writeLegacy(Scratch.expoSchema(version: 4), at: migrating)
    #expect(location.database()?.standardizedFileURL == migrating.standardizedFileURL)
    try scratch.writeLegacy(Scratch.expoSchema(version: 4))
    #expect(location.database()?.standardizedFileURL == location.privateDatabase.standardizedFileURL)
    try FileManager.default.createDirectory(at: location.quarantiningFolder, withIntermediateDirectories: true)
    #expect(location.database()?.standardizedFileURL == location.privateDatabase.standardizedFileURL)
    try FileManager.default.removeItem(at: location.privateDatabase)
    #expect(location.database() == nil)
  }

  @Test("A symlinked Expo folder is never followed")
  func symlinkedFolder() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let location = scratch.paths.legacyExpo
    let outside = scratch.root.appending(path: "outside", directoryHint: .isDirectory)
    try scratch.writeLegacy(Scratch.expoSchema(version: 4), at: outside.appending(path: LegacyExpoLocation.fileName))
    try FileManager.default.createDirectory(at: location.filesVisibleFolder.deletingLastPathComponent(), withIntermediateDirectories: true)
    try FileManager.default.createSymbolicLink(at: location.filesVisibleFolder, withDestinationURL: outside)
    #expect(location.database() == nil)
  }

  @Test("A newer Expo schema warns the user without blocking the browser from opening")
  func newerSchemaStillOpensBrowser() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    try scratch.writeLegacy(Scratch.expoSchema(version: 999))
    try scratch.writeExpoInboxAdd(id: "9A8B7C6D-5E4F-4031-A2B3-C4D5E6F70812", url: "https://pending.example/", title: "Pending")
    let runtime = CoreRuntime(flushDelay: .milliseconds(5), rulesCacheFile: scratch.rulesCache)
    runtime.setLegacyShares(system: scratch.paths.appGroupSystem, ledger: scratch.paths.legacySharesLedger)
    let report = await runtime.open(paths: scratch.paths)
    #expect(report.phase == .open)
    #expect(report.legacy == .newer)
    #expect(!runtime.legacyImportSettled)
    #expect(runtime.problem == .newerSchema)
    var events = runtime.events().makeAsyncIterator()
    #expect(await events.next() == .resync)
    #expect(await events.next() == .storageProblem(code: .newerSchema))
    #expect(runtime.tabsSnapshot().tabs.isEmpty)
    await runtime.close()
  }
}
