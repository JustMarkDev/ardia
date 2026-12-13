import CryptoKit
import Foundation

nonisolated public struct SyncPairing: Codable, Hashable, Sendable {
  public static let currentVersion = 1
  public static let largest = 64 * 1024

  public var version: Int
  public var deviceId: String
  public var deviceName: String
  public var folderBookmark: Data
  public var folderName: String
  public var folderIdentity: String
  public var folderSubfolder: String?
  public var chainSeen: Bool
  public var ghosts: [String]
  public var expoSeen: String?

  public init(
    deviceId: String, deviceName: String, folderBookmark: Data, folderName: String, folderIdentity: String, folderSubfolder: String? = nil,
    chainSeen: Bool = false, ghosts: [String] = [], expoSeen: String? = nil
  ) {
    version = Self.currentVersion
    self.deviceId = deviceId
    self.deviceName = deviceName
    self.folderBookmark = folderBookmark
    self.folderName = folderName
    self.folderIdentity = folderIdentity
    self.folderSubfolder = folderSubfolder
    self.chainSeen = chainSeen
    self.ghosts = Array(ghosts.suffix(16))
    self.expoSeen = expoSeen
  }

  public static func identity(of folder: URL) -> String {
    let digest = SHA256.hash(data: Data(folder.standardizedFileURL.path(percentEncoded: false).utf8))
    return digest.prefix(16).map { String(format: "%02x", $0) }.joined()
  }

  public static func resolveBookmark(_ bookmark: Data) -> URL? {
    var stale = false
    return try? URL(resolvingBookmarkData: bookmark, options: [.withoutUI], relativeTo: nil, bookmarkDataIsStale: &stale)
  }

  public static func cleanDeviceName(_ name: String) -> String {
    let trimmed = name.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) && !CharacterSet.illegalCharacters.contains($0) }
    let text = String(String.UnicodeScalarView(trimmed)).trimmingCharacters(in: .whitespacesAndNewlines)
    return String(text.prefix(64))
  }
}

nonisolated public struct SyncPairingStore: Sendable {
  public let file: URL

  public init(directory: URL) {
    file = directory.appending(path: "pairing.json")
  }

  public func load() -> SyncPairing? {
    guard let handle = try? FileHandle(forReadingFrom: file) else { return nil }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: SyncPairing.largest + 1), data.count <= SyncPairing.largest,
      let pairing = try? JSONDecoder().decode(SyncPairing.self, from: data), pairing.version == SyncPairing.currentVersion,
      !pairing.deviceId.isEmpty, pairing.deviceId.utf8.count <= 64
    else { return nil }
    return pairing
  }

  public func save(_ pairing: SyncPairing) throws {
    let data = try JSONEncoder().encode(pairing)
    try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
  }

  public func remove() {
    try? FileManager.default.removeItem(at: file)
  }
}
