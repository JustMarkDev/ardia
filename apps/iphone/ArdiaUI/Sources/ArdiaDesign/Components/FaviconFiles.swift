import CryptoKit
import Foundation

nonisolated public struct FaviconFiles: Sendable {
  static let folderName = "SiteIcons"
  static let largestTotal = 8 * 1024 * 1024
  static let retiredDatabase = "Cache.db"
  static let nameLength = SHA256.byteCount * 2

  let folder: URL
  let limit: Int

  init(folder: URL, limit: Int = FaviconFiles.largestTotal) {
    self.folder = folder
    self.limit = limit
    if FileManager.default.fileExists(atPath: folder.appending(path: Self.retiredDatabase).path(percentEncoded: false)) {
      try? FileManager.default.removeItem(at: folder)
    }
  }

  public static func standardFolder() -> URL? {
    FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.appending(path: folderName, directoryHint: .isDirectory)
  }

  static func standard() -> FaviconFiles? {
    standardFolder().map { FaviconFiles(folder: $0) }
  }

  func file(for host: String) -> URL {
    folder.appending(path: SHA256.hash(data: Data(host.utf8)).map { String(format: "%02x", $0) }.joined())
  }

  @concurrent
  func data(for host: String) async -> Data? {
    try? Data(contentsOf: file(for: host))
  }

  @concurrent
  func save(_ data: Data, for host: String) async {
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    #if os(iOS)
    try? data.write(to: file(for: host), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    #else
    try? data.write(to: file(for: host), options: .atomic)
    #endif
    dropOldest()
  }

  @concurrent
  func removeAll() async -> Bool {
    try? FileManager.default.removeItem(at: folder)
    return !FileManager.default.fileExists(atPath: folder.path(percentEncoded: false))
  }

  @concurrent
  func removeAll(except hosts: Set<String>) async {
    let kept = Set(hosts.map { file(for: $0).lastPathComponent })
    let stored = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
    for file in stored where file.lastPathComponent.count == Self.nameLength && !kept.contains(file.lastPathComponent) {
      try? FileManager.default.removeItem(at: file)
    }
  }

  private func dropOldest() {
    let keys: Set<URLResourceKey> = [.contentModificationDateKey, .fileSizeKey]
    let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: Array(keys))) ?? []
    let known = files.map { file in
      let values = try? file.resourceValues(forKeys: keys)
      return (file: file, date: values?.contentModificationDate ?? .distantPast, size: values?.fileSize ?? 0)
    }
    var total = known.reduce(0) { $0 + $1.size }
    for old in known.sorted(by: { $0.date < $1.date }) where total > limit {
      try? FileManager.default.removeItem(at: old.file)
      total -= old.size
    }
  }
}
