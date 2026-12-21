import Darwin
import Foundation

public nonisolated struct LinkKeyStore: Sendable {
  public static let fileName = "link-signing-key"
  public static let retiredFileName = "link-key"
  static let largestFile = 256

  public let directory: URL

  public init(directory: URL) {
    self.directory = directory
  }

  public static var shared: LinkKeyStore? {
    AppGroup.systemDirectory.map(LinkKeyStore.init(directory:))
  }

  public var file: URL { directory.appending(path: Self.fileName) }

  public enum Stored: Hashable, Sendable {
    case key(LinkKey)
    case missing
    case malformed
    case unreadable
  }

  public func load() -> LinkKey? {
    if case .key(let key) = Self.read(file) { return key }
    return nil
  }

  public func loadOrCreate(generate: () -> LinkKey? = LinkKey.generate) -> LinkKey? {
    try? FileManager.default.removeItem(at: directory.appending(path: Self.retiredFileName))
    switch Self.read(file) {
    case .key(let existing): return existing
    case .unreadable: return nil
    case .missing, .malformed: break
    }
    guard let fresh = generate() else { return nil }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      let staged = directory.appending(path: ".\(Self.fileName)-\(UUID().uuidString)")
      try Data(fresh.hex.utf8).write(to: staged, options: [.withoutOverwriting, .completeFileProtectionUntilFirstUserAuthentication])
      defer { try? FileManager.default.removeItem(at: staged) }
      if Self.hardLink(staged, to: file) { return fresh }
      switch Self.read(file) {
      case .key(let winner): return winner
      case .unreadable: return nil
      case .missing, .malformed: break
      }
      _ = try FileManager.default.replaceItemAt(file, withItemAt: staged)
      return load()
    } catch {
      return load()
    }
  }

  static func hardLink(_ source: URL, to target: URL) -> Bool {
    source.withUnsafeFileSystemRepresentation { from in
      target.withUnsafeFileSystemRepresentation { to in
        guard let from, let to else { return false }
        return link(from, to) == 0
      }
    }
  }

  static func read(_ file: URL) -> Stored {
    let descriptor = file.withUnsafeFileSystemRepresentation { path in
      path.map { open($0, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC) } ?? -1
    }
    guard descriptor >= 0 else { return errno == ENOENT ? .missing : .unreadable }
    let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
    var status = stat()
    guard fstat(descriptor, &status) == 0 else { return .unreadable }
    guard status.st_mode & S_IFMT == S_IFREG else { return .malformed }
    let data: Data
    do {
      data = try handle.read(upToCount: largestFile) ?? Data()
    } catch {
      return .unreadable
    }
    guard data.count == LinkKey.hexLength, let text = String(data: data, encoding: .ascii), let key = LinkKey(hex: text) else { return .malformed }
    return .key(key)
  }
}
