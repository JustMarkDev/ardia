import CryptoKit
import Darwin
import Foundation

public struct ShareRecents: Codable, Equatable, Sendable {
  public static let limit = 32
  private static let receiptLimit = 128
  public static let fileSizeLimit = 32 * 1024
  public static let repeatWindow: TimeInterval = 10

  public struct Use: Codable, Equatable, Sendable {
    public var spaceId: String
    public var macId: String
  }

  enum EnqueueResult: Sendable {
    case queued
    case pending
    case duplicate
    case failed
  }

  struct Send: Codable, Equatable, Sendable {
    var key: String
    var at: Date
    var id: UUID?
    var delivered: Bool?

    func matches(_ item: SystemInboxItem) -> Bool {
      id == item.id || (id == nil && at == item.created)
    }
  }

  public private(set) var uses: [Use] = []
  private var sends: [Send] = []
  public private(set) var macId: String?

  public init(macId: String? = nil) {
    self.macId = macId
  }

  static func key(url: URL, macId: String, spaceId: String?) -> String {
    let input = "\(macId)\n\(spaceId ?? "")\n\(url.absoluteString)"
    return Data(SHA256.hash(data: Data(input.utf8))).base64EncodedString()
  }

  private static func isCurrent(_ at: Date, now: Date) -> Bool {
    at <= now && now.timeIntervalSince(at) < repeatWindow
  }

  func isRepeat(_ key: String, now: Date, ignoring rejected: [SystemInboxItem]) -> Bool {
    sends.contains { send in
      send.key == key && Self.isCurrent(send.at, now: now) && !rejected.contains { send.matches($0) }
    }
  }

  func hasDeliveryReceipt(for id: UUID) -> Bool {
    sends.contains { $0.id == id && $0.delivered == true }
  }

  func noting(spaceId: String?, macId: String) -> ShareRecents {
    var next = self
    if let spaceId {
      next.uses.removeAll { $0.spaceId == spaceId && $0.macId == macId }
      next.uses.insert(Use(spaceId: spaceId, macId: macId), at: 0)
      next.uses = Array(next.uses.prefix(Self.limit))
    }
    next.macId = macId
    return next
  }

  func recording(_ key: String, at: Date, id: UUID) -> ShareRecents {
    var next = self
    next.sends.removeAll { $0.key == key || !Self.isCurrent($0.at, now: at) }
    next.sends.insert(Send(key: key, at: at, id: id, delivered: true), at: 0)
    next.sends = Array(next.sends.prefix(Self.receiptLimit))
    return next
  }

  func forgetting(_ key: String, for item: SystemInboxItem) -> ShareRecents {
    var next = self
    next.sends.removeAll { $0.key == key && $0.matches(item) }
    return next
  }

  func encoded() throws -> Data {
    var bounded = self
    let encoder = JSONEncoder()
    var data = try encoder.encode(bounded)
    while data.count > Self.fileSizeLimit && !bounded.uses.isEmpty {
      bounded.uses.removeLast()
      data = try encoder.encode(bounded)
    }
    while data.count > Self.fileSizeLimit && !bounded.sends.isEmpty {
      bounded.sends.removeLast()
      data = try encoder.encode(bounded)
    }
    return data
  }

  public func rank(of spaceId: String, on macId: String) -> Int? {
    uses.filter { $0.macId == macId }.firstIndex { $0.spaceId == spaceId }
  }
}

extension SystemStore {
  private static let shareRecentsWorker = DispatchQueue(label: "com.ardia.share-recents", qos: .utility)
  private static let shareRecentsLockTimeout: Duration = .milliseconds(250)

  var shareRecentsURL: URL { directory.appending(path: "share-recents.json") }

  public func loadShareRecents() -> ShareRecents {
    (try? readShareRecents()) ?? ShareRecents()
  }

  private func readShareRecents() throws -> ShareRecents {
    let file = shareRecentsURL
    do {
      let values = try file.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
      guard values.isRegularFile == true, let size = values.fileSize, size <= ShareRecents.fileSizeLimit else {
        throw CocoaError(.fileReadCorruptFile)
      }
      let data = try Data(contentsOf: file)
      guard data.count <= ShareRecents.fileSizeLimit else { throw CocoaError(.fileReadCorruptFile) }
      return try JSONDecoder().decode(ShareRecents.self, from: data)
    } catch let error as CocoaError where error.code == .fileNoSuchFile || error.code == .fileReadNoSuchFile {
      return ShareRecents()
    }
  }

  func enqueueShareSendOnWorker(_ item: SystemInboxItem, now: @escaping @Sendable () -> Date) async -> ShareRecents.EnqueueResult {
    await withCheckedContinuation { continuation in
      Self.shareRecentsWorker.async {
        continuation.resume(returning: enqueueShareSend(item, now: now))
      }
    }
  }

  func enqueueShareSend(_ item: SystemInboxItem, now: () -> Date = { .now }) -> ShareRecents.EnqueueResult {
    guard var item = Self.validated(item), let device = item.device, let url = item.url.flatMap(URL.init(string:)) else { return .failed }
    return withShareRecentsLock {
      let recents = loadShareRecents()
      let key = ShareRecents.key(url: url, macId: device.id, spaceId: item.spaceId)
      let at = now()
      let matching = pendingInbox().filter {
        $0.device?.id == device.id && $0.spaceId == item.spaceId && SharedLink.sendable($0.url) == url
      }
      if matching.contains(where: {
        $0.failure?.removesItem != true && !recents.hasDeliveryReceipt(for: $0.id)
          && $0.created <= at && !Self.isExpired($0, now: at)
      }) {
        return .pending
      }
      let rejected = matching.filter { $0.failure?.removesItem == true }
      if recents.isRepeat(key, now: at, ignoring: rejected) { return .duplicate }
      item.created = at
      guard enqueue(item) else { return .failed }
      let next = rejected.reduce(recents) { $0.forgetting(key, for: $1) }.noting(spaceId: item.spaceId, macId: device.id)
      if next != recents { try? saveShareRecents(next) }
      return .queued
    } ?? .failed
  }

  @concurrent
  public func finishShareSend(_ id: UUID, rejecting failure: ShareSendFailure? = nil, now: @escaping @Sendable () -> Date = { .now }) async -> Bool {
    if let failure {
      guard !Task.isCancelled, failure.removesItem, let item = inboxItem(id), item.device != nil,
        item.failure?.removesItem != true, update(ShareDelivery.withFailure(failure, on: item)) else { return false }
      _ = await withAvailableShareRecentsLock { forgetShareReceipt(for: item) }
      return true
    }

    return await withAvailableShareRecentsLock {
      guard let item = inboxItem(id), let device = item.device, item.failure?.removesItem != true else { return false }
      if let url = SharedLink.sendable(item.url) {
        let recents = loadShareRecents()
        if !recents.hasDeliveryReceipt(for: id) {
          let key = ShareRecents.key(url: url, macId: device.id, spaceId: item.spaceId)
          do {
            try saveShareRecents(recents.recording(key, at: now(), id: id))
          } catch {
            return false
          }
        }
      }
      return removeFromInbox(id)
    } ?? false
  }

  public func pendingShareSendsForDrain() -> [SystemInboxItem] {
    let sends = pendingInbox().filter { $0.device != nil && $0.failure?.removesItem != true }
    guard !sends.isEmpty else { return [] }
    let recents = loadShareRecents()
    return sends.filter { item in
      guard recents.hasDeliveryReceipt(for: item.id) else { return true }
      removeFromInbox(item.id)
      return false
    }
  }

  func cleanUpAcknowledgedRejection(
    _ item: SystemInboxItem,
    retryOnContention: Bool,
    retrySleep: (@Sendable (Duration) async throws -> Void)? = nil
  ) async -> Bool {
    if let cleaned = await cleanUpRejection(item) { return cleaned }
    if retryOnContention {
      let sleep: @Sendable (Duration) async throws -> Void = retrySleep ?? { try await Task.sleep(for: $0) }
      Task(priority: .utility) {
        for delay in [50, 100, 200, 400] {
          do { try await sleep(.milliseconds(delay)) } catch { return }
          if await cleanUpRejection(item) != nil { return }
        }
      }
    }
    return false
  }

  private func cleanUpRejection(_ item: SystemInboxItem) async -> Bool? {
    await withAvailableShareRecentsLock {
      guard let current = inboxItem(item.id) else { return !contains(item.id) }
      guard current.failure == item.failure, current.failure?.removesItem == true else { return false }
      return forgetShareReceipt(for: current) && removeFromInbox(current.id)
    }
  }

  private func forgetShareReceipt(for item: SystemInboxItem) -> Bool {
    guard let device = item.device, let url = SharedLink.sendable(item.url) else { return true }
    do {
      let recents = try readShareRecents()
      let key = ShareRecents.key(url: url, macId: device.id, spaceId: item.spaceId)
      let next = recents.forgetting(key, for: item)
      if next != recents { try saveShareRecents(next) }
      return true
    } catch {
      return false
    }
  }

  private func saveShareRecents(_ recents: ShareRecents) throws {
    try recents.encoded().write(to: shareRecentsURL, options: [.atomic, Self.fileProtection])
  }

  private func openShareRecentsLock() -> Int32 {
    let lock = directory.appending(path: ".share-recents.lock")
    let existing = lock.withUnsafeFileSystemRepresentation { path in
      path.map { Darwin.open($0, O_RDWR | O_CLOEXEC) } ?? -1
    }
    if existing >= 0 || errno != ENOENT { return existing }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    } catch {
      return -1
    }
    return lock.withUnsafeFileSystemRepresentation { path in
      path.map { Darwin.open($0, O_CREAT | O_RDWR | O_CLOEXEC, 0o600) } ?? -1
    }
  }

  private func withShareRecentsLock<T>(_ work: () -> T) -> T? {
    let fd = openShareRecentsLock()
    guard fd >= 0 else { return nil }
    defer { Darwin.close(fd) }
    let clock = ContinuousClock()
    let end = clock.now + Self.shareRecentsLockTimeout
    repeat {
      if flock(fd, LOCK_EX | LOCK_NB) == 0 { return work() }
      guard errno == EWOULDBLOCK || errno == EINTR else { return nil }
      Thread.sleep(forTimeInterval: 0.01)
    } while clock.now < end
    return nil
  }

  @concurrent
  private func withAvailableShareRecentsLock<T: Sendable>(_ work: @Sendable () -> T) async -> T? {
    guard !Task.isCancelled else { return nil }
    let fd = openShareRecentsLock()
    guard fd >= 0 else { return nil }
    defer { Darwin.close(fd) }
    let clock = ContinuousClock()
    let end = clock.now + Self.shareRecentsLockTimeout
    while !Task.isCancelled && clock.now < end {
      if flock(fd, LOCK_EX | LOCK_NB) == 0 {
        return Task.isCancelled ? nil : work()
      }
      guard errno == EWOULDBLOCK || errno == EINTR else { return nil }
      do {
        try await clock.sleep(until: min(end, clock.now + .milliseconds(10)))
      } catch {
        return nil
      }
    }
    return nil
  }
}
