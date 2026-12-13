import CryptoKit
import Darwin
import Foundation

nonisolated enum DurableFile {
  static func write(_ data: Data, to file: URL, staging: URL) -> Bool {
    let folder = file.deletingLastPathComponent()
    do {
      try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    } catch {
      return false
    }
    let stagingPath = staging.path(percentEncoded: false)
    Darwin.unlink(stagingPath)
    let handle = Darwin.open(stagingPath, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    guard handle >= 0 else { return false }
    let written = data.withUnsafeBytes { buffer -> Bool in
      var offset = 0
      while offset < buffer.count {
        let count = Darwin.write(handle, buffer.baseAddress!.advanced(by: offset), buffer.count - offset)
        if count < 0, errno == EINTR { continue }
        guard count > 0 else { return false }
        offset += count
      }
      return true
    }
    let synced = written && Darwin.fsync(handle) == 0
    Darwin.close(handle)
    guard synced, Darwin.rename(stagingPath, file.path(percentEncoded: false)) == 0 else {
      Darwin.unlink(stagingPath)
      return false
    }
    let directory = Darwin.open(folder.path(percentEncoded: false), O_RDONLY)
    if directory >= 0 {
      Darwin.fsync(directory)
      Darwin.close(directory)
    }
    return true
  }

  static func read(_ file: URL, limit: Int) -> Data? {
    guard let values = try? file.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
      values.isRegularFile == true, let size = values.fileSize, size <= limit
    else { return nil }
    guard let data = try? Data(contentsOf: file), data.count <= limit else { return nil }
    return data
  }

  static func exists(_ file: URL) -> Bool {
    FileManager.default.fileExists(atPath: file.path(percentEncoded: false))
  }
}

nonisolated struct InboxLedger: Equatable, Sendable {
  static let memory = 2_000
  static let largestFile = 1024 * 1024

  private(set) var handled: [String] = []
  private var members: Set<String> = []
  var finishedDigest: String?

  init(handled: [String] = [], finishedDigest: String? = nil) {
    self.finishedDigest = finishedDigest
    remember(handled)
  }

  func contains(_ id: String) -> Bool { members.contains(id) }

  mutating func remember(_ ids: some Sequence<String>) {
    for id in ids where !id.isEmpty && members.insert(id).inserted { handled.append(id) }
    let overflow = handled.count - Self.memory
    guard overflow > 0 else { return }
    for id in handled[..<overflow] { members.remove(id) }
    handled.removeFirst(overflow)
  }

  mutating func prepareRemovals(_ inbox: LegacyPhoneInbox, at file: URL) -> Bool {
    let old = Set(handled.filter { $0.hasPrefix("removal:space:") || $0.hasPrefix("removal:everywhere|") })
    guard !old.isEmpty else { return true }
    var remaining = old
    let matches = inbox.removals.filter { removal in
      let key = Self.removal(removal.legacyIdentity)
      return finishedDigest == nil ? remaining.remove(key) != nil : old.contains(key)
    }
    if let finishedDigest, finishedDigest != inbox.digest, !matches.isEmpty { return false }
    handled.removeAll { old.contains($0) }
    members.subtract(old)
    remember(matches.map { Self.removal($0.identity) })
    return save(to: file)
  }

  static func tab(_ key: String) -> String { "tab:" + key }
  static func removal(_ identity: String) -> String { "removal:" + identity }
  static func share(_ id: UUID) -> String { "share:" + id.uuidString.lowercased() }

  static func load(_ file: URL) -> InboxLedger {
    guard let data = DurableFile.read(file, limit: largestFile),
      let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    else { return InboxLedger() }
    let handled = (object["handled"] as? [Any])?.compactMap { $0 as? String } ?? []
    return InboxLedger(handled: handled, finishedDigest: object["finished"] as? String)
  }

  @discardableResult
  func save(to file: URL) -> Bool {
    var object: [String: Any] = ["v": 1, "handled": handled]
    if let finishedDigest { object["finished"] = finishedDigest }
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return false }
    return DurableFile.write(data, to: file, staging: file.deletingLastPathComponent().appending(path: ".\(file.lastPathComponent).partial"))
  }
}

nonisolated struct LegacyReceivedTab: Hashable, Sendable {
  var key: String
  var url: String
  var title: String
  var fromDevice: String
  var fromDeviceId: String
  var profileSyncId: String
}

nonisolated struct LegacyRemoval: Hashable, Sendable {
  var entryId: Int64
  var profileSyncId: String?
  var urls: [String]
  var includesUnassigned: Bool

  var receipt: String { SHA256.hash(data: Data(identity.utf8)).hexText }

  var identity: String { "entry:\(entryId)|\(legacyIdentity)" }

  var legacyIdentity: String {
    let digest = SHA256.hash(data: Data(urls.sorted().joined(separator: "\n").utf8)).hexText
    let scope = profileSyncId.map { "space:" + $0 } ?? "everywhere"
    return "\(scope)|\(includesUnassigned ? 1 : 0)|\(digest)"
  }
}

nonisolated struct LegacyPhoneInbox: Equatable, Sendable {
  static let largestFile = 8 * 1024 * 1024

  var received: [LegacyReceivedTab] = []
  var removals: [LegacyRemoval] = []
  var digest: String

  static func read(_ file: URL) -> LegacyPhoneInbox? {
    guard let data = DurableFile.read(file, limit: largestFile) else { return nil }
    return parse(data)
  }

  static func parse(_ data: Data) -> LegacyPhoneInbox? {
    guard !data.isEmpty, let value = try? JSONSerialization.jsonObject(with: data) else { return nil }
    let entries: [Any]
    var applied = Set<String>()
    if let list = value as? [Any] {
      entries = list
    } else if let object = value as? [String: Any], object["v"] as? Int == 2, let list = object["entries"] as? [Any] {
      entries = list
      if let keys = object["applied"] {
        guard let keys = keys as? [String] else { return nil }
        applied = Set(keys)
      }
    } else {
      return nil
    }
    var inbox = LegacyPhoneInbox(digest: SHA256.hash(data: data).hexText)
    var seen = Set<String>()
    for raw in entries {
      guard let entry = raw as? [String: Any], let entryId = entry["id"] as? Int64, let tabs = entry["received"] as? [Any], let removals = entry["removals"] as? [Any] else { return nil }
      let parsedTabs = tabs.compactMap(receivedTab)
      let parsedRemovals = removals.compactMap { removal($0, entryId: entryId) }
      guard parsedTabs.count == tabs.count, parsedRemovals.count == removals.count else { return nil }
      for received in parsedTabs where !applied.contains(received.key) && seen.insert(received.key).inserted {
        inbox.received.append(received)
      }
      inbox.removals.append(contentsOf: parsedRemovals.filter { !$0.urls.isEmpty })
    }
    return inbox
  }

  private static func receivedTab(_ value: Any) -> LegacyReceivedTab? {
    guard let tab = value as? [String: Any], let key = tab["key"] as? String, !key.isEmpty, let url = tab["url"] as? String,
      let title = tab["title"] as? String, let fromDevice = tab["fromDevice"] as? String,
      let fromDeviceId = tab["fromDeviceId"] as? String, tab["sentAt"] is NSNumber, let profile = tab["profileSyncId"] as? String
    else { return nil }
    return LegacyReceivedTab(key: key, url: url, title: title, fromDevice: fromDevice, fromDeviceId: fromDeviceId, profileSyncId: profile)
  }

  private static func removal(_ value: Any, entryId: Int64) -> LegacyRemoval? {
    guard let removal = value as? [String: Any], let urls = removal["urls"] as? [String] else { return nil }
    let profile: String?
    switch removal["profileSyncId"] {
    case let text as String: profile = text
    case nil, is NSNull: profile = nil
    default: return nil
    }
    if let flag = removal["includesUnassigned"], !(flag is Bool) { return nil }
    return LegacyRemoval(entryId: entryId, profileSyncId: profile, urls: Array(Set(urls)).sorted(), includesUnassigned: (removal["includesUnassigned"] as? Bool) ?? false)
  }
}

nonisolated struct LegacyShare: Equatable, Sendable {
  enum Kind: Equatable, Sendable {
    case open
    case add
    case send(deviceId: String)
  }

  static let lifetimeMs: Int64 = 7 * 24 * 3_600_000
  static let largestItem = 64 * 1024
  static let lastingFailures: Set<String> = ["expired", "unsupported", "missingSpace", "oversized"]

  var id: UUID
  var kind: Kind
  var url: String
  var title: String
  var createdMs: Int64
  var spaceId: String?
  var failedForGood: Bool

  static func parse(_ data: Data, id: UUID) -> LegacyShare? {
    guard let item = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
      let stored = (item["id"] as? String).flatMap(UUID.init(uuidString:)), stored == id,
      let action = item["action"] as? [String: Any], action.count == 1, let name = action.keys.first,
      let url = item["url"] as? String, let created = (item["created"] as? NSNumber)?.doubleValue
    else { return nil }
    let createdMilliseconds = (Date(timeIntervalSinceReferenceDate: created).timeIntervalSince1970 * 1000).rounded()
    guard createdMilliseconds.isFinite, abs(createdMilliseconds) < 1e15 else { return nil }
    let kind: Kind
    switch name {
    case "open": kind = .open
    case "add": kind = .add
    case "send":
      guard let body = action[name] as? [String: Any], let device = body["to"] as? [String: Any], let deviceId = device["id"] as? String else { return nil }
      kind = .send(deviceId: deviceId)
    default: return nil
    }
    return LegacyShare(
      id: id, kind: kind, url: url, title: item["title"] as? String ?? "", createdMs: Int64(createdMilliseconds),
      spaceId: item["submittedSpaceId"] as? String ?? item["spaceId"] as? String,
      failedForGood: (item["failure"] as? String).map(lastingFailures.contains) ?? false)
  }

  var wireKey: String { id.uuidString.lowercased() }

  var outboxId: String {
    String(format: "%013lld", min(max(createdMs, 0), 9_999_999_999_999)) + "-" + wireKey
  }

  func envelope(nowMs: Int64) -> Data? {
    var object: [String: Any] = ["v": 1, "id": outboxId, "createdMs": min(max(createdMs, 0), nowMs), "url": url]
    switch kind {
    case .open:
      object["kind"] = "open"
    case .add:
      object["kind"] = "addTab"
      object["title"] = title
      object["spaceId"] = spaceId ?? NSNull()
    case .send(let deviceId):
      object["kind"] = "sendToMac"
      object["sendKey"] = wireKey
      object["title"] = title
      object["deviceId"] = deviceId
      object["spaceId"] = spaceId ?? NSNull()
    }
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes]),
      data.count <= Self.largestItem
    else { return nil }
    return data
  }

  func isStale(nowMs: Int64) -> Bool {
    nowMs - createdMs >= Self.lifetimeMs
  }
}

nonisolated enum LegacyShareInbox {
  static let outboxLimit = 100
  private static let lock = NSLock()

  @discardableResult
  static func handOff(system: URL, ledgerFile: URL, now: Date = .now) -> Int {
    lock.withLock { handOffLocked(system: system, ledgerFile: ledgerFile, nowMs: Int64((now.timeIntervalSince1970 * 1000).rounded())) }
  }

  private static func handOffLocked(system: URL, ledgerFile: URL, nowMs: Int64) -> Int {
    let inbox = system.appending(path: "Inbox", directoryHint: .isDirectory)
    guard let files = try? FileManager.default.contentsOfDirectory(at: inbox, includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey]) else { return 0 }
    var items: [(UUID, URL)] = files.compactMap { file in
      guard file.pathExtension == "json", let id = UUID(uuidString: file.deletingPathExtension().lastPathComponent) else { return nil }
      return (id, file)
    }
    guard !items.isEmpty else { return 0 }
    items.sort { $0.1.lastPathComponent < $1.1.lastPathComponent }
    var ledger = InboxLedger.load(ledgerFile)
    let before = ledger
    let outbox = system.appending(path: "Outbox", directoryHint: .isDirectory)
    let consumed = system.appending(path: "ConsumedOpens", directoryHint: .isDirectory)
    var waiting = waitingCount(outbox)
    var written = 0
    var shares: [LegacyShare] = []
    for (id, file) in items where !ledger.contains(InboxLedger.share(id)) {
      guard let data = DurableFile.read(file, limit: LegacyShare.largestItem) else { continue }
      guard let share = LegacyShare.parse(data, id: id) else {
        ledger.remember([InboxLedger.share(id)])
        continue
      }
      shares.append(share)
    }
    shares.sort { $0.createdMs < $1.createdMs }
    for share in shares {
      let mark = InboxLedger.share(share.id)
      if share.isStale(nowMs: nowMs) || share.failedForGood
        || (share.kind == .open && DurableFile.exists(consumed.appending(path: share.id.uuidString)))
      {
        ledger.remember([mark])
        continue
      }
      let outboxId = share.outboxId
      let target = outbox.appending(path: outboxId + ".json")
      if DurableFile.exists(target) {
        ledger.remember([mark])
        continue
      }
      guard waiting < outboxLimit else { break }
      guard let envelope = share.envelope(nowMs: nowMs) else {
        ledger.remember([mark])
        continue
      }
      guard DurableFile.write(envelope, to: target, staging: outbox.appending(path: ".tmp-\(outboxId).json")) else { continue }
      ledger.remember([mark])
      waiting += 1
      written += 1
    }
    if ledger != before { ledger.save(to: ledgerFile) }
    return written
  }

  private static func waitingCount(_ outbox: URL) -> Int {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: outbox.path(percentEncoded: false))) ?? []
    return names.count { $0.hasSuffix(".json") && !$0.hasPrefix(".") }
  }
}

extension Digest {
  nonisolated var hexText: String { map { String(format: "%02x", $0) }.joined() }
}
