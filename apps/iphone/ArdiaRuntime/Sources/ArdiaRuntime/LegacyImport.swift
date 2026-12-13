import ArdiaCoreKit
import Darwin
import Foundation

nonisolated public enum LegacyOutcome: Hashable, Sendable {
  case imported(tabs: UInt32, visits: UInt32, settings: UInt32)
  case alreadyImported
  case nothingToImport
  case unreadable
  case newer
  case failed
  case skipped
}

nonisolated public struct LegacyExpoLocation: Hashable, Sendable {
  public static let fileName = "browser.db"

  public let filesVisibleFolder: URL
  public let privateFolder: URL

  public init(filesVisibleFolder: URL, privateFolder: URL) {
    self.filesVisibleFolder = filesVisibleFolder
    self.privateFolder = privateFolder
  }

  public var privateDatabase: URL { privateFolder.appending(path: Self.fileName) }
  public var filesVisibleDatabase: URL { filesVisibleFolder.appending(path: Self.fileName) }

  public var migratingFolder: URL { sibling("migrating") }
  public var quarantiningFolder: URL { sibling("quarantining") }

  public func database() -> URL? {
    if Self.kind(quarantiningFolder) != nil {
      return Self.database(in: privateFolder)
    }
    return Self.database(in: privateFolder) ?? Self.database(in: migratingFolder) ?? Self.database(in: filesVisibleFolder)
  }

  private func sibling(_ suffix: String) -> URL {
    privateFolder.deletingLastPathComponent().appending(path: "\(privateFolder.lastPathComponent)-\(suffix)", directoryHint: .isDirectory)
  }

  static func database(in folder: URL) -> URL? {
    guard Self.kind(folder.deletingLastPathComponent()) == S_IFDIR, Self.kind(folder) == S_IFDIR else { return nil }
    let file = folder.appending(path: fileName)
    return Self.kind(file) == S_IFREG ? file : nil
  }

  static func kind(_ url: URL) -> mode_t? {
    let path = url.path(percentEncoded: false)
    let entry = path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
    var metadata = stat()
    guard lstat(entry, &metadata) == 0 else { return nil }
    return metadata.st_mode & S_IFMT
  }
}

nonisolated public enum LegacyExpoShares {
  public static let fileName = "LegacyExpo.shares.json"
  static let largestFile = 1024 * 1024

  public static func settled(in data: URL) -> Set<UUID> {
    let file = data.appending(path: fileName)
    guard LegacyExpoLocation.kind(file) == S_IFREG, let contents = try? Data(contentsOf: file), contents.count <= largestFile,
      let ids = try? JSONDecoder().decode([String].self, from: contents)
    else { return [] }
    return Set(ids.compactMap(UUID.init(uuidString:)))
  }

  static func settle(data: URL, system: URL?, ledgerFile: URL) {
    guard let system else { return }
    let settled = settled(in: data)
    guard !settled.isEmpty else { return }
    let inbox = system.appending(path: "Inbox", directoryHint: .isDirectory)
    guard let names = try? FileManager.default.contentsOfDirectory(atPath: inbox.path(percentEncoded: false)) else { return }
    let waiting = names.compactMap { name -> UUID? in
      guard name.hasSuffix(".json") else { return nil }
      return UUID(uuidString: String(name.dropLast(5)))
    }
    var ledger = InboxLedger.load(ledgerFile)
    let marks = waiting.filter(settled.contains).map(InboxLedger.share).filter { !ledger.contains($0) }
    guard !marks.isEmpty else { return }
    ledger.remember(marks)
    ledger.save(to: ledgerFile)
  }
}

nonisolated enum LegacyExpoImport {
  static let attempts = 2

  static func run(_ client: CoreClient, paths: CorePaths) async -> LegacyOutcome {
    var outcome = LegacyOutcome.failed
    for _ in 0..<attempts {
      outcome = await attempt(client)
      guard outcome == .failed, !Task.isCancelled else { break }
    }
    switch outcome {
    case .imported, .alreadyImported:
      LegacyExpoShares.settle(data: paths.data, system: paths.appGroupSystem, ledgerFile: paths.legacySharesLedger)
    case .nothingToImport, .unreadable, .newer, .failed, .skipped:
      break
    }
    return outcome
  }

  private static func attempt(_ client: CoreClient) async -> LegacyOutcome {
    do {
      switch try await client.importLegacy() {
      case .imported(let counts): return .imported(tabs: counts.tabs, visits: counts.visits, settings: counts.settings)
      case .alreadyImported: return .alreadyImported
      case .nothingToImport: return .nothingToImport
      case .unreadable: return .unreadable
      case .newer: return .newer
      }
    } catch {
      return .failed
    }
  }
}
