import ArdiaRuntime
import Foundation
import SQLite3

struct Scratch {
  let root: URL

  init() throws {
    root = FileManager.default.temporaryDirectory.appending(path: "ardia-runtime-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
  }

  var paths: CorePaths { CorePaths.scratch(in: root) }
  var rulesCache: URL { root.appending(path: "rules-manifest.json") }

  func remove() {
    try? FileManager.default.removeItem(at: root)
  }

  func openRuntime(importsLegacy: Bool = true) async -> (CoreRuntime, CoreOpenReport) {
    let runtime = CoreRuntime(flushDelay: .milliseconds(5), rulesCacheFile: rulesCache)
    let report = await runtime.open(paths: paths, importsLegacy: importsLegacy)
    return (runtime, report)
  }

  static let expoMigrations: [[String]] = [
    [
      "CREATE TABLE tabs (id TEXT PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, created INTEGER NOT NULL, lastActive INTEGER NOT NULL, archivedAt INTEGER, position REAL NOT NULL, profileSyncId TEXT, faviconUrl TEXT, themeColorHex TEXT, snapshotFileName TEXT, origin TEXT NOT NULL, receivedKey TEXT, receivedFromDevice TEXT)",
      "CREATE TABLE tab_state (id TEXT PRIMARY KEY NOT NULL, data BLOB NOT NULL)",
      "CREATE TABLE visits (id INTEGER PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, visitedAt INTEGER NOT NULL, profileSyncId TEXT, transition TEXT NOT NULL)",
      "CREATE TABLE preferences (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)",
    ],
    ["ALTER TABLE tabs ADD COLUMN pinnedKey TEXT"],
    [
      "CREATE TABLE share_add_acknowledgements (key TEXT PRIMARY KEY NOT NULL)",
      "CREATE TRIGGER retain_share_add_acknowledgement AFTER DELETE ON tabs WHEN OLD.origin = 'share' AND OLD.receivedKey GLOB 'share-*' BEGIN INSERT OR IGNORE INTO share_add_acknowledgements (key) VALUES (OLD.receivedKey); END",
    ],
    ["ALTER TABLE share_add_acknowledgements ADD COLUMN acknowledgedAt INTEGER"],
  ]

  static func expoSchema(version: Int) -> [String] {
    Array(expoMigrations.prefix(version).joined()) + ["PRAGMA user_version = \(version)"]
  }

  var expoInbox: URL? { paths.appGroupSystem?.appending(path: "Inbox", directoryHint: .isDirectory) }

  func writeExpoInboxAdd(id: String, url: String, title: String) throws {
    guard let inbox = expoInbox else { throw ScratchProblem.sqlite }
    try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
    let created = Int(Date().timeIntervalSinceReferenceDate) - 60
    let json = #"{"id":"\#(id)","action":{"add":{}},"url":"\#(url)","title":"\#(title)","created":\#(created)}"#
    try Data(json.utf8).write(to: inbox.appending(path: "\(id).json"))
  }

  func writeLegacy(_ statements: [String], at file: URL? = nil) throws {
    let file = file ?? paths.legacyExpoDatabase
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    var db: OpaquePointer?
    guard sqlite3_open(file.path(percentEncoded: false), &db) == SQLITE_OK else { throw ScratchProblem.sqlite }
    defer { sqlite3_close(db) }
    for statement in statements {
      guard sqlite3_exec(db, statement, nil, nil, nil) == SQLITE_OK else { throw ScratchProblem.sqlite }
    }
  }

  func writeLegacyWithLiveWAL(_ statements: [String]) throws {
    let file = paths.legacyExpoDatabase
    let folder = file.deletingLastPathComponent()
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let staging = root.appending(path: "expo-staging", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
    let source = staging.appending(path: "browser.db")
    var db: OpaquePointer?
    guard sqlite3_open(source.path(percentEncoded: false), &db) == SQLITE_OK else { throw ScratchProblem.sqlite }
    defer { sqlite3_close(db) }
    for statement in ["PRAGMA journal_mode = WAL", "PRAGMA wal_autocheckpoint = 0"] + statements {
      guard sqlite3_exec(db, statement, nil, nil, nil) == SQLITE_OK else { throw ScratchProblem.sqlite }
    }
    for suffix in ["", "-wal", "-shm"] {
      try FileManager.default.copyItem(at: staging.appending(path: "browser.db" + suffix), to: folder.appending(path: "browser.db" + suffix))
    }
  }

  var legacyFamily: [URL] {
    let file = paths.legacyExpoDatabase
    return ["", "-wal", "-shm"].map { file.deletingLastPathComponent().appending(path: file.lastPathComponent + $0) }
  }

  func writeLegacyBytes(_ data: Data) throws {
    let file = paths.legacyExpoDatabase
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: file)
  }
}

enum ScratchProblem: Error {
  case sqlite
}
