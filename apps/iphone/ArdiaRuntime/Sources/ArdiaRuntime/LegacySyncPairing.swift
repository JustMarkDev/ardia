import CryptoKit
import Foundation

nonisolated public enum LegacySyncPairing {
  public static let expoFile = "sync.json"
  public static let handledFile = "sync.expo-handled"
  public static let retireFile = "retire.json"
  public static let subfolderNames: Set<String> = ["Ardia Sync", "Netnyahoo Sync"]

  public enum Outcome: Hashable, Sendable {
    case nothing
    case migrated(SyncPairing)
    case later
    case lost(retiring: [String])
    case stopping(SyncPairing)
  }

  struct ExpoMeta: Decodable {
    struct Folder: Decodable {
      var bookmark: Data
      var subfolder: String?
      var name: String
    }

    var deviceId: String?
    var deviceName: String?
    var folder: Folder?
    var enabled: Bool?
    var outOfSync: Bool?
    var chainSeen: Bool?
    var retiringDeviceId: String?
  }

  struct RetireList: Codable {
    var deviceIds: [String]
  }

  public static func migrate(
    directory: URL,
    defaultDeviceName: String,
    readEntropy: (String) throws(KeychainProblem) -> Data,
    resolveFolder: (Data) -> URL? = SyncPairing.resolveBookmark
  ) -> Outcome {
    let source = directory.appending(path: expoFile)
    guard let data = readCapped(source), !wasHandled(data, directory: directory),
      let meta = try? JSONDecoder().decode(ExpoMeta.self, from: data)
    else { return .nothing }
    guard meta.enabled == true else { return stopping(meta, expo: data, directory: directory, defaultDeviceName: defaultDeviceName, resolveFolder: resolveFolder) }
    guard let deviceId = meta.deviceId, isDeviceId(deviceId) else { return .nothing }
    let ghosts = [meta.retiringDeviceId].compactMap(\.self).filter { isDeviceId($0) && $0 != deviceId }
    guard meta.outOfSync != true else { return lose([deviceId] + ghosts, expo: data, directory: directory) }
    let entropy: Data
    do {
      entropy = try readEntropy(deviceId)
    } catch .missing {
      return lose([deviceId] + ghosts, expo: data, directory: directory)
    } catch {
      return .later
    }
    guard entropy.count == 32,
      let pairing = makePairing(deviceId, meta: meta, ghosts: ghosts, expo: data, defaultDeviceName: defaultDeviceName, resolveFolder: resolveFolder)
    else { return lose([deviceId] + ghosts, expo: data, directory: directory) }
    do {
      try SyncPairingStore(directory: directory).save(pairing)
    } catch {
      return .later
    }
    markHandled(data, directory: directory)
    return .migrated(pairing)
  }

  private static func makePairing(
    _ deviceId: String, meta: ExpoMeta, ghosts: [String], expo: Data, defaultDeviceName: String, resolveFolder: (Data) -> URL?
  ) -> SyncPairing? {
    guard let folder = meta.folder, !folder.bookmark.isEmpty, folder.bookmark.count <= SyncPairing.largest / 2,
      folder.subfolder.map(subfolderNames.contains) ?? true
    else { return nil }
    let name = SyncPairing.cleanDeviceName(meta.deviceName ?? "")
    let identity = resolveFolder(folder.bookmark).map { expoIdentity(scope: $0, subfolder: folder.subfolder) } ?? ""
    return SyncPairing(
      deviceId: deviceId,
      deviceName: name.isEmpty ? defaultDeviceName : name,
      folderBookmark: folder.bookmark,
      folderName: SyncPairing.cleanDeviceName(folder.subfolder ?? folder.name),
      folderIdentity: identity,
      folderSubfolder: folder.subfolder,
      chainSeen: meta.chainSeen ?? false,
      ghosts: ghosts,
      expoSeen: fingerprint(expo)
    )
  }

  private static func stopping(_ meta: ExpoMeta, expo: Data, directory: URL, defaultDeviceName: String, resolveFolder: (Data) -> URL?) -> Outcome {
    guard let deviceId = meta.retiringDeviceId, isDeviceId(deviceId),
      let pairing = makePairing(deviceId, meta: meta, ghosts: [], expo: expo, defaultDeviceName: defaultDeviceName, resolveFolder: resolveFolder)
    else { return .nothing }
    do {
      try SyncStopping.record(pairing, directory: directory)
    } catch {
      return .later
    }
    markHandled(expo, directory: directory)
    return .stopping(pairing)
  }

  public static func expoStamp(directory: URL) -> String {
    readCapped(directory.appending(path: expoFile)).map(fingerprint) ?? ""
  }

  public static func expoChanged(since seen: String?, directory: URL) -> Bool {
    guard let seen, let now = readCapped(directory.appending(path: expoFile)).map(fingerprint) else { return false }
    return now != seen
  }

  public static func expoReferences(_ deviceId: String, directory: URL) -> Bool {
    let source = directory.appending(path: expoFile)
    guard FileManager.default.fileExists(atPath: source.path(percentEncoded: false)) else { return false }
    guard let data = readCapped(source), let meta = try? JSONDecoder().decode(ExpoMeta.self, from: data) else { return true }
    return meta.deviceId == deviceId || meta.retiringDeviceId == deviceId
  }

  public static func expoIdentity(scope: URL, subfolder: String?) -> String {
    let folder = subfolder.map { scope.appending(path: $0, directoryHint: .isDirectory) } ?? scope
    return folder.resolvingSymlinksInPath().standardizedFileURL.absoluteString
  }

  public static func retiring(directory: URL) -> [String] {
    guard let data = readCapped(directory.appending(path: retireFile)),
      let list = try? JSONDecoder().decode(RetireList.self, from: data)
    else { return [] }
    return list.deviceIds.filter(isDeviceId)
  }

  public static func clearRetiring(directory: URL) {
    try? FileManager.default.removeItem(at: directory.appending(path: retireFile))
  }

  static func isDeviceId(_ id: String) -> Bool {
    !id.isEmpty && id.utf8.count <= 64
      && id.unicodeScalars.allSatisfy { ("a"..."z").contains($0) || ("A"..."Z").contains($0) || ("0"..."9").contains($0) || $0 == "-" || $0 == "_" }
  }

  private static func lose(_ deviceIds: [String], expo: Data, directory: URL) -> Outcome {
    let known = retiring(directory: directory)
    let all = Array((known + deviceIds.filter { !known.contains($0) }).suffix(16))
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try JSONEncoder().encode(RetireList(deviceIds: all))
        .write(to: directory.appending(path: retireFile), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    } catch {
      return .later
    }
    markHandled(expo, directory: directory)
    return .lost(retiring: all)
  }

  static func fingerprint(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
  }

  private static func wasHandled(_ expo: Data, directory: URL) -> Bool {
    guard let marker = readCapped(directory.appending(path: handledFile)) else { return false }
    return String(decoding: marker, as: UTF8.self) == fingerprint(expo)
  }

  private static func markHandled(_ expo: Data, directory: URL) {
    try? Data(fingerprint(expo).utf8)
      .write(to: directory.appending(path: handledFile), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
  }

  private static func readCapped(_ file: URL) -> Data? {
    guard let handle = try? FileHandle(forReadingFrom: file) else { return nil }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: SyncPairing.largest + 1), data.count <= SyncPairing.largest else { return nil }
    return data
  }
}
