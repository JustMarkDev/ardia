import Foundation

nonisolated public struct SyncStopping: Codable, Hashable, Sendable {
  public static let currentVersion = 1
  public static let file = "stopping.json"
  public static let mostGhosts = 16

  public var version: Int
  public var pending: SyncPairing?
  public var ghosts: [String]

  public init(pending: SyncPairing?, ghosts: [String]) {
    version = Self.currentVersion
    self.pending = pending
    self.ghosts = Self.unique(ghosts, excluding: pending?.deviceId)
  }

  public var deviceIds: [String] { (pending.map { [$0.deviceId] } ?? []) + ghosts }

  public static func unique(_ ids: [String], excluding: String?) -> [String] {
    var seen = Set<String>()
    let kept = ids.filter { $0 != excluding && LegacySyncPairing.isDeviceId($0) && seen.insert($0).inserted }
    return Array(kept.suffix(mostGhosts))
  }

  static func url(_ directory: URL) -> URL { directory.appending(path: file) }

  public static func load(directory: URL) -> SyncStopping? {
    guard let handle = try? FileHandle(forReadingFrom: url(directory)) else { return nil }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: SyncPairing.largest + 1), data.count <= SyncPairing.largest,
      let stored = try? JSONDecoder().decode(SyncStopping.self, from: data), stored.version == currentVersion
    else { return nil }
    let pending = stored.pending.flatMap { LegacySyncPairing.isDeviceId($0.deviceId) ? $0 : nil }
    return SyncStopping(pending: pending, ghosts: stored.ghosts)
  }

  public static func record(_ pairing: SyncPairing, directory: URL) throws {
    let previous = load(directory: directory)
    try SyncStopping(pending: pairing, ghosts: (previous?.deviceIds ?? []) + pairing.ghosts).save(directory: directory)
  }

  public static func ghost(_ ids: [String], directory: URL) throws {
    guard !ids.isEmpty else { return }
    let previous = load(directory: directory)
    try SyncStopping(pending: previous?.pending, ghosts: (previous?.ghosts ?? []) + ids).save(directory: directory)
  }

  public static func landed(_ deviceId: String, directory: URL) throws {
    guard let previous = load(directory: directory), previous.pending?.deviceId == deviceId else { return }
    guard !previous.ghosts.isEmpty else { return clear(directory: directory) }
    try SyncStopping(pending: nil, ghosts: previous.ghosts).save(directory: directory)
  }

  public static func clear(directory: URL) {
    try? FileManager.default.removeItem(at: url(directory))
  }

  func save(directory: URL) throws {
    guard pending != nil || !ghosts.isEmpty else { return Self.clear(directory: directory) }
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try JSONEncoder().encode(self).write(to: Self.url(directory), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
  }
}
