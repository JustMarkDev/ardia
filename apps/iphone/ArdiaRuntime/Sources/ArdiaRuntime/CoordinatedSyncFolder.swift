import ArdiaCoreKit
import Foundation

nonisolated public final class CoordinatedSyncFolder: SyncFolder {
  public let root: URL
  public let watcher: SyncFolderWatcher
  private let scope: URL
  private let accessing: Bool

  public init(root: URL, subfolder: String? = nil, securityScoped: Bool = true) {
    scope = root
    self.root = (subfolder.map { root.appending(path: $0, directoryHint: .isDirectory) } ?? root).standardizedFileURL
    accessing = securityScoped && root.startAccessingSecurityScopedResource()
    watcher = SyncFolderWatcher(root: self.root)
  }

  deinit {
    watcher.stop()
    if accessing { scope.stopAccessingSecurityScopedResource() }
  }

  public static func isSafe(_ path: String) -> Bool {
    guard path.utf8.count <= 1024, !path.hasPrefix("/"), !path.contains("\0") else { return false }
    if path.isEmpty { return true }
    return path.split(separator: "/", omittingEmptySubsequences: false).allSatisfy { !$0.isEmpty && $0 != "." && $0 != ".." }
  }

  func url(_ path: String) throws(SyncFolderError) -> URL {
    guard Self.isSafe(path) else { throw .Unexpected }
    let url = path.isEmpty ? root : root.appending(path: path)
    guard url.standardizedFileURL.path(percentEncoded: false).hasPrefix(root.path(percentEncoded: false)) else { throw .Unexpected }
    return url
  }

  private func coordinate<T>(_ url: URL, writing: Bool, options: NSFileCoordinator.ReadingOptions = [], _ body: (URL) throws -> T) throws -> T {
    var coordinationError: NSError?
    var result: Result<T, any Error>?
    if writing { watcher.noteOwnWrite(url) }
    let coordinator = NSFileCoordinator(filePresenter: watcher)
    if writing {
      coordinator.coordinate(writingItemAt: url, options: .forReplacing, error: &coordinationError) { url in
        result = Result { try body(url) }
        watcher.noteWritten(url)
      }
    } else {
      coordinator.coordinate(readingItemAt: url, options: options, error: &coordinationError) { url in
        result = Result { try body(url) }
      }
    }
    if let coordinationError { throw Self.folderError(coordinationError) }
    guard let result else { throw SyncFolderError.Unavailable }
    do {
      return try result.get()
    } catch let error as SyncFolderError {
      throw error
    } catch {
      throw Self.folderError(error)
    }
  }

  static func folderError(_ error: any Error) -> SyncFolderError {
    let error = error as NSError
    if error.domain == NSCocoaErrorDomain {
      switch error.code {
      case NSFileNoSuchFileError, NSFileReadNoSuchFileError: return .Missing
      case NSFileWriteFileExistsError: return .Exists
      case NSUserCancelledError: return .TimedOut
      default: return .Unavailable
      }
    }
    if error.domain == NSPOSIXErrorDomain {
      switch error.code {
      case Int(ENOENT): return .Missing
      case Int(EEXIST): return .Exists
      case Int(ETIMEDOUT): return .TimedOut
      default: return .Unavailable
      }
    }
    return .Unexpected
  }

  public func list(path: String) throws -> [FolderEntry] {
    let directory = try url(path)
    let keys: [URLResourceKey] = [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey, .ubiquitousItemDownloadingStatusKey]
    return try coordinate(directory, writing: false) { directory in
      let contents = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: keys, options: [])
      return contents.prefix(20_000).map { item in
        let values = try? item.resourceValues(forKeys: Set(keys))
        let status = values?.ubiquitousItemDownloadingStatus
        let downloaded = SyncFolderWatcher.ContentIdentity.readable(status)
        return FolderEntry(
          name: item.lastPathComponent,
          directory: values?.isDirectory ?? false,
          size: UInt64(max(0, values?.fileSize ?? 0)),
          modifiedMs: values?.contentModificationDate.map { $0.unixMilliseconds },
          downloaded: downloaded
        )
      }
    }
  }

  public func read(path: String, maxBytes: UInt64) throws -> Data {
    let file = try url(path)
    return try coordinate(file, writing: false, options: .withoutChanges) { file in
      let handle = try FileHandle(forReadingFrom: file)
      defer { try? handle.close() }
      let limit = Int(min(maxBytes, UInt64(Int32.max)))
      let data = try handle.read(upToCount: limit + 1) ?? Data()
      guard data.count <= limit else { throw SyncFolderError.TooLarge }
      return data
    }
  }

  public func write(path: String, bytes: Data) throws {
    let file = try url(path)
    try coordinate(file, writing: true) { file in
      try bytes.write(to: file, options: .atomic)
    }
  }

  public func createDirectory(path: String) throws {
    let directory = try url(path)
    try coordinate(directory, writing: true) { directory in
      var isDirectory: ObjCBool = false
      if FileManager.default.fileExists(atPath: directory.path(percentEncoded: false), isDirectory: &isDirectory) {
        throw SyncFolderError.Exists
      }
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }
  }

  public func remove(path: String) throws {
    let file = try url(path)
    guard !path.isEmpty else { throw SyncFolderError.Unexpected }
    var coordinationError: NSError?
    var failure: (any Error)?
    watcher.noteOwnWrite(file)
    NSFileCoordinator(filePresenter: watcher).coordinate(writingItemAt: file, options: .forDeleting, error: &coordinationError) { file in
      do {
        try FileManager.default.removeItem(at: file)
      } catch {
        failure = error
      }
    }
    if let coordinationError { throw Self.folderError(coordinationError) }
    if let failure { throw Self.folderError(failure) }
  }

  public func startDownload(path: String) {
    guard let file = try? url(path) else { return }
    try? FileManager.default.startDownloadingUbiquitousItem(at: file)
  }
}

nonisolated public final class ProtectedLocalStore: LocalStore {
  public let directory: URL

  public init(directory: URL) {
    self.directory = directory
  }

  static func name(_ file: LocalFile) -> String {
    switch file {
    case .state: "sync-state.nns"
    case .journal: "sync-journal.nns"
    case .snapshot: "sync-snapshot.nns"
    case .fresh: "sync-fresh.json"
    }
  }

  static func isSafeReason(_ reason: String) -> Bool {
    !reason.isEmpty && reason.utf8.count <= 32
      && reason.unicodeScalars.allSatisfy { ("a"..."z").contains($0) || ("0"..."9").contains($0) || $0 == "-" }
  }

  private func url(_ file: LocalFile) -> URL { directory.appending(path: Self.name(file)) }

  public func read(file: LocalFile) throws -> Data? {
    let url = url(file)
    guard FileManager.default.fileExists(atPath: url.path(percentEncoded: false)) else { return nil }
    do {
      let handle = try FileHandle(forReadingFrom: url)
      defer { try? handle.close() }
      return try handle.readToEnd() ?? Data()
    } catch {
      throw Self.storeError(error)
    }
  }

  public func write(file: LocalFile, bytes: Data) throws {
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try bytes.write(to: url(file), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    } catch {
      throw Self.storeError(error)
    }
  }

  public func remove(file: LocalFile) throws {
    do {
      try FileManager.default.removeItem(at: url(file))
    } catch let error as NSError where error.domain == NSCocoaErrorDomain && error.code == NSFileNoSuchFileError {
      return
    } catch {
      throw Self.storeError(error)
    }
  }

  public func setAside(file: LocalFile, reason: String) throws {
    guard Self.isSafeReason(reason) else { throw LocalStoreError.Unexpected }
    let source = url(file)
    guard FileManager.default.fileExists(atPath: source.path(percentEncoded: false)) else { return }
    let target = directory.appending(path: Self.name(file) + ".aside-" + reason + "-" + String(Date().unixMilliseconds))
    do {
      try FileManager.default.moveItem(at: source, to: target)
    } catch {
      throw Self.storeError(error)
    }
  }

  static func storeError(_ error: any Error) -> LocalStoreError {
    let error = error as NSError
    if error.domain == NSCocoaErrorDomain, error.code == NSFileReadNoPermissionError || error.code == NSFileWriteNoPermissionError {
      return .Unavailable
    }
    if error.domain == NSPOSIXErrorDomain, error.code == Int(EPERM) || error.code == Int(EACCES) {
      return .Unavailable
    }
    return .Unexpected
  }
}
