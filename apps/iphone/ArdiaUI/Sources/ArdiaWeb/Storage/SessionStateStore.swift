import Foundation
import Synchronization

nonisolated public final class SessionStateStore: Sendable {
  public static let longest = 4 * 1024 * 1024

  enum Change: Equatable, Sendable {
    case write(Data)
    case remove
    case prune(Set<String>)
  }

  private struct Queue {
    var changes: [String: Change] = [:]
    var order: [String] = []
    var draining = false
    var idle: [CheckedContinuation<Void, Never>] = []
  }

  private static let pruneKey = "\u{0}prune"

  public let directory: URL?
  private let queue = Mutex(Queue())

  public init(directory: URL?) {
    self.directory = directory
  }

  public static func standard() -> SessionStateStore {
    let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
    return SessionStateStore(directory: base?.appending(path: "ArdiaWeb/Sessions", directoryHint: .isDirectory))
  }

  public func save(_ data: Data, for tabID: String) {
    guard data.count <= Self.longest, file(for: tabID) != nil else { return }
    enqueue(.write(data), for: tabID)
  }

  public func remove(_ tabID: String) {
    guard file(for: tabID) != nil else { return }
    enqueue(.remove, for: tabID)
  }

  public func prune(keeping tabIDs: Set<String>) {
    enqueue(.prune(tabIDs), for: Self.pruneKey)
  }

  @concurrent
  public func removeAll() async -> Bool {
    let start = queue.withLock { queue in
      queue.changes = [Self.pruneKey: .prune([])]
      queue.order = [Self.pruneKey]
      guard !queue.draining else { return false }
      queue.draining = true
      return true
    }
    if start { Task { await drain() } }
    await flushed()
    return directory.map { TabFileName.noneLeft(extension: "session", in: $0) } ?? true
  }

  @concurrent
  public func load(_ tabID: String) async -> Data? {
    switch queue.withLock({ $0.changes[tabID] }) {
    case .write(let data): return data
    case .remove: return nil
    case .prune, nil: break
    }
    guard let file = file(for: tabID) else { return nil }
    guard let size = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize, size > 0, size <= Self.longest else { return nil }
    return try? Data(contentsOf: file, options: .mappedIfSafe)
  }

  public func flushed() async {
    await withCheckedContinuation { continuation in
      let waiting = queue.withLock { queue in
        guard queue.draining else { return false }
        queue.idle.append(continuation)
        return true
      }
      if !waiting { continuation.resume() }
    }
  }

  func file(for tabID: String) -> URL? {
    guard let directory, let name = TabFileName.make(tabID, extension: "session") else { return nil }
    return directory.appending(path: name)
  }

  private func enqueue(_ change: Change, for key: String) {
    let start = queue.withLock { queue in
      if queue.changes.updateValue(change, forKey: key) == nil { queue.order.append(key) }
      guard !queue.draining else { return false }
      queue.draining = true
      return true
    }
    if start { Task { await drain() } }
  }

  @concurrent
  private func drain() async {
    while let (key, change) = next() {
      apply(change, for: key)
      queue.withLock { queue in
        if queue.changes[key] == change, queue.order.first == key {
          queue.changes[key] = nil
          queue.order.removeFirst()
        }
      }
    }
  }

  private func next() -> (String, Change)? {
    let (item, waiting) = queue.withLock { queue -> ((String, Change)?, [CheckedContinuation<Void, Never>]) in
      while let key = queue.order.first {
        if let change = queue.changes[key] { return ((key, change), []) }
        queue.order.removeFirst()
      }
      queue.draining = false
      let waiting = queue.idle
      queue.idle.removeAll()
      return (nil, waiting)
    }
    for continuation in waiting { continuation.resume() }
    return item
  }

  private func apply(_ change: Change, for key: String) {
    switch change {
    case .write(let data): write(data, for: key)
    case .remove: delete(key)
    case .prune(let kept): prune(kept)
    }
  }

  private func write(_ data: Data, for tabID: String) {
    guard let file = file(for: tabID), let directory else { return }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      #if os(iOS)
      try data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      #else
      try data.write(to: file, options: .atomic)
      #endif
    } catch {
      delete(tabID)
    }
  }

  private func delete(_ tabID: String) {
    guard let file = file(for: tabID) else { return }
    try? FileManager.default.removeItem(at: file)
  }

  private func prune(_ tabIDs: Set<String>) {
    guard let directory, let names = try? FileManager.default.contentsOfDirectory(atPath: directory.path(percentEncoded: false)) else { return }
    let kept = Set(tabIDs.compactMap { TabFileName.make($0, extension: "session") })
    for name in names where name.hasSuffix(".session") && !kept.contains(name) {
      try? FileManager.default.removeItem(at: directory.appending(path: name))
    }
  }
}
