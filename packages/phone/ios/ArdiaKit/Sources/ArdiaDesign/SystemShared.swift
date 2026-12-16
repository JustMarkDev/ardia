import ArdiaBrowser
import ArdiaSync
import Foundation

public enum SystemLink: Equatable, Sendable {
  case search(query: String?)
  case voiceSearch
  case incognito
  case open(URL)
  case tab(UUID)
  case macTabs
  case inbox

  public var url: URL {
    var components = URLComponents()
    components.scheme = BrowserURL.browseScheme
    switch self {
    case .search(let query):
      components.host = "search"
      if let query, !query.isEmpty { components.queryItems = [URLQueryItem(name: "q", value: query)] }
    case .voiceSearch:
      components.host = "voice"
    case .incognito:
      components.host = "incognito"
    case .open(let target):
      components.host = "open"
      components.queryItems = [URLQueryItem(name: "url", value: target.absoluteString)]
    case .tab(let id):
      components.host = "tab"
      components.path = "/" + id.uuidString
    case .macTabs:
      components.host = "mac-tabs"
    case .inbox:
      components.host = "inbox"
    }
    return components.url ?? URL(string: "\(BrowserURL.browseScheme)://search")!
  }

  public init?(_ url: URL) {
    guard url.scheme?.lowercased() == BrowserURL.browseScheme,
      let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
      let host = components.host?.lowercased()
    else { return nil }
    let query = components.queryItems?.first { $0.name == "q" }?.value?
      .trimmingCharacters(in: .whitespacesAndNewlines)
    let cleanQuery = query.flatMap { $0.isEmpty ? nil : $0 }
    switch host {
    case "search": self = .search(query: cleanQuery)
    case "voice": self = .voiceSearch
    case "incognito": self = .incognito
    case "mac-tabs": self = .macTabs
    case "inbox": self = .inbox
    case "open":
      guard let value = components.queryItems?.first(where: { $0.name == "url" })?.value,
        let target = URL(string: value), let scheme = target.scheme?.lowercased(),
        scheme == "http" || scheme == "https"
      else { return nil }
      self = .open(target)
    case "tab":
      guard let id = UUID(uuidString: String(components.path.drop { $0 == "/" })) else { return nil }
      self = .tab(id)
    default:
      return nil
    }
  }
}

public struct SystemTab: Codable, Equatable, Hashable, Identifiable, Sendable {
  public var title: String
  public var url: String
  public var favicon: String?

  public var id: String { url }

  public init(title: String, url: String, favicon: String? = nil) {
    self.title = title
    self.url = url
    self.favicon = favicon
  }

  public var displayTitle: String {
    let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
    if !trimmed.isEmpty { return trimmed }
    return host ?? url
  }

  public var host: String? {
    guard let host = URLComponents(string: url)?.host?.lowercased() else { return nil }
    return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
  }
}

public struct SystemDevice: Codable, Equatable, Hashable, Identifiable, Sendable {
  public typealias Kind = SyncedDevice.Kind

  public var id: String
  public var name: String
  public var kind: Kind

  public init(id: String, name: String, kind: Kind) {
    self.id = id
    self.name = name
    self.kind = kind
  }

  fileprivate func sanitized() -> SystemDevice? {
    guard let id = SystemText.identifier(id, limit: SystemSpace.idLimit) else { return nil }
    return SystemDevice(id: id, name: SystemText.label(name, limit: SystemMac.nameLimit), kind: kind)
  }

  public var symbol: String {
    switch kind {
    case .mac: name.localizedCaseInsensitiveContains("imac") ? "desktopcomputer" : "laptopcomputer"
    case .phone: "iphone"
    }
  }
}

public struct SystemDeviceTabs: Codable, Equatable, Hashable, Identifiable, Sendable {
  public var device: SystemDevice
  public var tabs: [SystemTab]

  public var id: String { device.id }

  public init(device: SystemDevice, tabs: [SystemTab]) {
    self.device = device
    self.tabs = tabs
  }
}

public struct SystemSnapshot: Codable, Equatable, Sendable {
  public static let currentVersion = 1
  public static let tabLimitPerDevice = 8

  public var version: Int
  public var isSyncEnabled: Bool
  public var macTabs: [SystemDeviceTabs]
  public var sendTargets: [SystemDevice]
  public var gradient: [String]
  public var darkGradient: [String]?
  public var color: String?
  public var spaces: [SystemSpace]?
  public var macs: [SystemMac]?
  public var exportedAt: Date?

  public static let spaceLimit = 64
  public static let macLimit = 8

  public init(
    isSyncEnabled: Bool = false,
    macTabs: [SystemDeviceTabs] = [],
    sendTargets: [SystemDevice] = [],
    gradient: [String] = [],
    darkGradient: [String]? = nil,
    color: String? = nil,
    spaces: [SystemSpace]? = nil,
    macs: [SystemMac]? = nil,
    exportedAt: Date? = nil
  ) {
    version = Self.currentVersion
    self.isSyncEnabled = isSyncEnabled
    self.macTabs = macTabs
    self.sendTargets = sendTargets
    self.gradient = gradient
    self.darkGradient = darkGradient
    self.color = color
    self.spaces = spaces
    self.macs = macs
    self.exportedAt = exportedAt
  }

  public func sanitized() -> SystemSnapshot {
    var copy = self
    if let macs {
      let kept = macs.compactMap { $0.sanitized() }
      var seen = Set<String>()
      copy.macs = Array(kept.filter { seen.insert($0.id).inserted }.prefix(Self.macLimit))
    }
    if let spaces {
      let known = Set(copy.macs?.map(\.id) ?? [])
      var seen = Set<String>()
      copy.spaces = Array(spaces.compactMap { $0.sanitized(knownMacs: known) }.filter { seen.insert($0.id).inserted }.prefix(Self.spaceLimit))
    }
    return copy
  }

  public func spaces(receivedBy macId: String) -> [SystemSpace] {
    (spaces ?? []).filter { $0.receivers.contains(macId) }
  }

  public var look: ProfileLook {
    ProfileLook(colorName: color, themeColors: gradient, darkThemeColors: darkGradient)
  }

  public static let empty = SystemSnapshot()

  public var faviconNames: Set<String> {
    Set(macTabs.flatMap { $0.tabs.compactMap(\.favicon) })
  }
}

public struct SystemInboxItem: Codable, Equatable, Identifiable, Sendable {
  public enum Action: Codable, Equatable, Sendable {
    case open
    case send(to: SystemDevice)
    case add
  }

  public var id: UUID
  public var action: Action
  public var url: String?
  public var title: String
  public var created: Date
  public var spaceId: String?
  public var attempts: Int?
  public var failure: ShareSendFailure?
  public var surfaced: Bool?
  public var submitted: Bool?
  public var submittedSpaceId: String?

  public var sendStateSpaceId: String? { submittedSpaceId ?? (submitted == true ? nil : spaceId) }

  public init(id: UUID = UUID(), action: Action, url: String?, title: String, created: Date = .now, spaceId: String? = nil) {
    self.id = id
    self.action = action
    self.url = url
    self.title = title
    self.created = created
    self.spaceId = spaceId
  }

  public var device: SystemDevice? {
    if case .send(let device) = action { return device }
    return nil
  }
}

public struct SystemStore: Sendable {
  public static let inboxLifetime: TimeInterval = 7 * 24 * 3600
  public static let snapshotSizeLimit = 512 * 1024
  public static let inboxItemSizeLimit = 64 * 1024
  public static let inboxCapacity = 100
  public static let outboxSignal = "com.ardia.browser.ios.share-outbox"
  static let fileProtection = Data.WritingOptions.completeFileProtectionUntilFirstUserAuthentication

  public let directory: URL

  public init(directory: URL) {
    self.directory = directory
  }

  public static var shared: SystemStore? {
    guard let container = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: BrowserStore.appGroupIdentifier) else { return nil }
    return SystemStore(directory: container.appending(path: "System", directoryHint: .isDirectory))
  }

  var snapshotURL: URL { directory.appending(path: "snapshot.json") }
  public var faviconDirectory: URL { directory.appending(path: "Favicons", directoryHint: .isDirectory) }
  var inboxDirectory: URL { directory.appending(path: "Inbox", directoryHint: .isDirectory) }

  public func loadSnapshot() -> SystemSnapshot {
    guard Self.size(of: snapshotURL).map({ $0 <= Self.snapshotSizeLimit }) == true,
      let data = try? Data(contentsOf: snapshotURL),
      let snapshot = try? JSONDecoder().decode(SystemSnapshot.self, from: data),
      snapshot.version == SystemSnapshot.currentVersion
    else { return .empty }
    return snapshot.sanitized()
  }

  static func size(of file: URL) -> Int? {
    (try? file.resourceValues(forKeys: [.fileSizeKey]))?.fileSize
  }

  @discardableResult
  public func save(_ snapshot: SystemSnapshot) -> Bool {
    var bounded = snapshot.sanitized()
    bounded.gradient = Array(bounded.gradient.compactMap(SystemText.hexColor).prefix(SystemSpace.gradientLimit))
    bounded.darkGradient = bounded.darkGradient.map { Array($0.compactMap(SystemText.hexColor).prefix(SystemSpace.gradientLimit)) }
    bounded.color = bounded.color.flatMap(SystemText.color)
    bounded.sendTargets = Array(bounded.sendTargets.lazy.compactMap { $0.sanitized() }.prefix(SystemSnapshot.macLimit))
    bounded.macTabs = Array(bounded.macTabs.lazy.compactMap { group -> SystemDeviceTabs? in
      guard let device = group.device.sanitized() else { return nil }
      let tabs = group.tabs.prefix(SystemSnapshot.tabLimitPerDevice).compactMap { tab -> SystemTab? in
        guard let url = SharedLink.sendable(tab.url) else { return nil }
        let favicon = tab.favicon.flatMap { SystemText.identifier($0, limit: 64) }
        return SystemTab(title: SharedLink.title(tab.title), url: url.absoluteString, favicon: favicon)
      }
      return SystemDeviceTabs(device: device, tabs: tabs)
    }.prefix(SystemSnapshot.macLimit))
    let encoder = JSONEncoder()
    guard var data = try? encoder.encode(bounded) else { return false }
    while data.count > Self.snapshotSizeLimit {
      guard let group = bounded.macTabs.indices.max(by: { bounded.macTabs[$0].tabs.count < bounded.macTabs[$1].tabs.count }),
        !bounded.macTabs[group].tabs.isEmpty
      else { return false }
      bounded.macTabs[group].tabs.removeLast()
      guard let trimmed = try? encoder.encode(bounded) else { return false }
      data = trimmed
    }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try data.write(to: snapshotURL, options: [.atomic, Self.fileProtection])
    } catch {
      return false
    }
    removeFavicons(except: bounded.faviconNames)
    return true
  }

  public func faviconURL(named name: String) -> URL {
    faviconDirectory.appending(path: name)
  }

  public func hasFavicon(named name: String) -> Bool {
    FileManager.default.fileExists(atPath: faviconURL(named: name).path(percentEncoded: false))
  }

  @discardableResult
  public func saveFavicon(_ data: Data, named name: String) -> Bool {
    do {
      try FileManager.default.createDirectory(at: faviconDirectory, withIntermediateDirectories: true)
      try data.write(to: faviconURL(named: name), options: .atomic)
      return true
    } catch {
      return false
    }
  }

  func removeFavicons(except keep: Set<String>) {
    guard let names = try? FileManager.default.contentsOfDirectory(atPath: faviconDirectory.path(percentEncoded: false)) else { return }
    for name in names where !keep.contains(name) {
      try? FileManager.default.removeItem(at: faviconURL(named: name))
    }
  }

  public static func faviconName(forHost host: String) -> String {
    var hash: UInt64 = 0xCBF2_9CE4_8422_2325
    for byte in host.lowercased().utf8 {
      hash ^= UInt64(byte)
      hash = hash &* 0x0000_0100_0000_01B3
    }
    return String(hash, radix: 16) + ".png"
  }

  @discardableResult
  public func enqueue(_ item: SystemInboxItem) -> Bool {
    guard let item = Self.validated(item) else { return false }
    let file = inboxFile(item.id)
    if !FileManager.default.fileExists(atPath: file.path(percentEncoded: false)), inboxCount(for: item.action) >= Self.inboxCapacity { return false }
    return write(item, to: file)
  }

  @discardableResult
  public func update(_ item: SystemInboxItem) -> Bool {
    let file = inboxFile(item.id)
    guard FileManager.default.fileExists(atPath: file.path(percentEncoded: false)) else { return false }
    return write(item, to: file)
  }

  public func contains(_ id: UUID) -> Bool {
    FileManager.default.fileExists(atPath: inboxFile(id).path(percentEncoded: false))
  }

  private func write(_ item: SystemInboxItem, to file: URL) -> Bool {
    let encoder = JSONEncoder()
    encoder.outputFormatting = .withoutEscapingSlashes
    guard let data = try? encoder.encode(item), data.count <= Self.inboxItemSizeLimit else { return false }
    do {
      try FileManager.default.createDirectory(at: inboxDirectory, withIntermediateDirectories: true)
      try data.write(to: file, options: [.atomic, Self.fileProtection])
      return true
    } catch {
      return false
    }
  }

  static func validated(_ item: SystemInboxItem) -> SystemInboxItem? {
    var clean = item
    clean.title = SharedLink.title(item.title)
    for spaceId in [item.spaceId, item.submittedSpaceId].compactMap({ $0 }) {
      guard SystemText.identifier(spaceId, limit: SystemSpace.idLimit) != nil else { return nil }
    }
    switch item.action {
    case .open, .add:
      guard let url = SharedLink.sendable(item.url) else { return nil }
      clean.url = url.absoluteString
    case .send(let device):
      guard let url = SharedLink.sendable(item.url), SystemText.identifier(device.id, limit: SystemSpace.idLimit) != nil else { return nil }
      clean.url = url.absoluteString
      clean.action = .send(to: SystemDevice(id: device.id, name: SystemText.label(device.name, limit: SystemMac.nameLimit), kind: device.kind))
    }
    return clean
  }

  private func inboxFile(_ id: UUID) -> URL {
    inboxDirectory.appending(path: id.uuidString + ".json")
  }

  private func inboxFiles() -> [URL] {
    let files = try? FileManager.default.contentsOfDirectory(at: inboxDirectory, includingPropertiesForKeys: Array(Self.inboxFileKeys))
    return (files ?? []).filter { $0.pathExtension == "json" }
  }

  private func inboxCount(for action: SystemInboxItem.Action) -> Int {
    let files = inboxFiles()
    guard files.count >= Self.inboxCapacity else { return files.count }
    return files.count { file in
      let item = readInboxFile(file, read: { try Data(contentsOf: $0, options: .mappedIfSafe) })
      return (item?.action == .add) == (action == .add)
    }
  }

  public static func isExpired(_ item: SystemInboxItem, now: Date) -> Bool {
    now.timeIntervalSince(item.created) >= inboxLifetime
  }

  public func pendingInbox() -> [SystemInboxItem] {
    pendingInbox(read: { try Data(contentsOf: $0, options: .mappedIfSafe) })
  }

  func pendingInbox(read: (URL) throws -> Data) -> [SystemInboxItem] {
    inboxFiles().compactMap { readInboxFile($0, read: read) }.sorted { $0.created < $1.created }
  }

  public func inboxItem(_ id: UUID) -> SystemInboxItem? {
    readInboxFile(inboxFile(id), read: { try Data(contentsOf: $0, options: .mappedIfSafe) })
  }

  public func pendingShareOpens(now: Date = .now) -> [SystemInboxItem] {
    pendingInbox().filter { $0.action == .open }.compactMap { item in
      guard !hasConsumedShareOpen(item.id), !Self.isExpired(item, now: now), let item = Self.validated(item) else {
        removeFromInbox(item.id)
        return nil
      }
      return item
    }
  }

  public func pendingShareAdds() -> [SystemInboxItem] {
    pendingInbox().compactMap { item in
      guard item.action == .add else { return nil }
      return Self.validated(item)
    }
  }

  @discardableResult
  public func acknowledgeShareAdd(_ id: UUID) -> Bool {
    let file = inboxFile(id)
    do {
      _ = try FileManager.default.attributesOfItem(atPath: file.path(percentEncoded: false))
      guard inboxItem(id)?.action == .add else { return false }
      try FileManager.default.removeItem(at: file)
      return true
    } catch let error as CocoaError {
      return error.code == .fileNoSuchFile || error.code == .fileReadNoSuchFile
    } catch {
      return false
    }
  }

  private static let inboxFileKeys: Set<URLResourceKey> = [.fileSizeKey, .isRegularFileKey]

  private func readInboxFile(_ file: URL, read: (URL) throws -> Data) -> SystemInboxItem? {
    guard let values = try? file.resourceValues(forKeys: Self.inboxFileKeys), values.isRegularFile == true, let size = values.fileSize else { return nil }
    guard let id = UUID(uuidString: file.deletingPathExtension().lastPathComponent), size <= Self.inboxItemSizeLimit else {
      quarantine(file)
      return nil
    }
    guard let data = try? read(file) else { return nil }
    guard data.count <= Self.inboxItemSizeLimit,
      var item = try? JSONDecoder().decode(SystemInboxItem.self, from: data), item.id == id
    else {
      quarantine(file)
      return nil
    }
    item.attempts = item.attempts.map { max(0, $0) }
    item.title = SharedLink.title(item.title)
    if let device = item.device {
      item.action = .send(to: SystemDevice(id: device.id, name: SystemText.label(device.name, limit: SystemMac.nameLimit), kind: device.kind))
    }
    return item
  }

  private func quarantine(_ file: URL) {
    let quarantine = directory.appending(path: "InvalidInbox", directoryHint: .isDirectory)
    try? FileManager.default.createDirectory(at: quarantine, withIntermediateDirectories: true)
    try? FileManager.default.moveItem(at: file, to: quarantine.appending(path: UUID().uuidString))
  }

  public var hasPendingSends: Bool {
    pendingInbox().contains { $0.device != nil && $0.failure?.removesItem != true }
  }

  @discardableResult
  public func removeFromInbox(_ id: UUID) -> Bool {
    (try? FileManager.default.removeItem(at: inboxFile(id))) != nil
  }

  @MainActor
  public func presentFailure(_ item: SystemInboxItem, using present: () async throws -> Bool) async {
    guard let failure = item.failure, (try? await present()) == true else { return }
    await acknowledgeFailure(item.id, failure: failure)
  }

  public func pendingShareFailures() -> [SystemInboxItem] {
    pendingInbox().filter { $0.device != nil && ShareDelivery.needsSurfacing($0) }
  }

  @MainActor
  public func nextShareFailure(
    isAppActive: () -> Bool,
    wasDelivered: (UUID, ShareSendFailure) -> Bool,
    cancelPending: (UUID, ShareSendFailure) -> Void
  ) async -> SystemInboxItem? {
    guard isAppActive() else { return nil }
    for item in pendingShareFailures() {
      guard let failure = item.failure else { continue }
      if wasDelivered(item.id, failure) {
        await acknowledgeFailure(item.id, failure: failure)
        guard isAppActive() else { return nil }
        continue
      }
      cancelPending(item.id, failure)
      return item
    }
    return nil
  }

  @MainActor
  @discardableResult
  public func acknowledgeFailure(_ id: UUID, failure: ShareSendFailure) async -> Bool {
    await acknowledgeFailure(id, failure: failure, retrySleep: nil)
  }

  @MainActor
  @discardableResult
  func acknowledgeFailure(
    _ id: UUID,
    failure: ShareSendFailure,
    retrySleep: (@Sendable (Duration) async throws -> Void)?
  ) async -> Bool {
    guard var item = inboxItem(id), item.failure == failure else { return false }
    if item.surfaced != true {
      item.surfaced = true
      guard update(item) else {
        guard failure.removesItem else { return false }
        return await cleanUpAcknowledgedRejection(item, retryOnContention: false)
      }
    } else if !failure.removesItem {
      return false
    }
    if failure.removesItem {
      _ = await cleanUpAcknowledgedRejection(item, retryOnContention: true, retrySleep: retrySleep)
    }
    return true
  }
}

public enum OutboxSignal {
  public static func post() {
    CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(SystemStore.outboxSignal as CFString), nil, nil, true)
  }
}
