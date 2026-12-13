import Foundation

public nonisolated struct SnapshotStore: Sendable {
  public static let fileName = "snapshot.json"
  public static let sizeLimit = 512 * 1024

  public let directory: URL

  public init(directory: URL) {
    self.directory = directory
  }

  public static var shared: SnapshotStore? {
    AppGroup.systemDirectory.map(SnapshotStore.init(directory:))
  }

  public var file: URL { directory.appending(path: Self.fileName) }

  public func load() -> SystemSnapshot {
    guard let handle = try? FileHandle(forReadingFrom: file) else { return .empty }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: Self.sizeLimit + 1) else { return .empty }
    return Self.decode(data)
  }

  public static func decode(_ data: Data) -> SystemSnapshot {
    guard data.count <= sizeLimit,
      let snapshot = try? JSONDecoder().decode(SystemSnapshot.self, from: data),
      snapshot.version == SystemSnapshot.currentVersion
    else { return .empty }
    return snapshot.sanitized()
  }

  public static func encode(_ snapshot: SystemSnapshot) -> Data? {
    let encoder = JSONEncoder()
    encoder.outputFormatting = .sortedKeys
    guard let data = try? encoder.encode(snapshot.sanitized()), data.count <= sizeLimit else { return nil }
    return data
  }

  @discardableResult
  public func save(_ snapshot: SystemSnapshot) -> Bool {
    guard let data = Self.encode(snapshot) else { return false }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      return true
    } catch {
      return false
    }
  }
}
