import ArdiaCoreKit
import ArdiaDeck
import ArdiaLibrary
import ArdiaSettings
import ArdiaShell
@testable import ArdiaWeb
import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("Adapters over the real core", .timeLimit(.minutes(1)))
struct AdapterTests {
  @Test("The deck lists open tabs, closes one with undo and moves tabs")
  func deck() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let model = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: model)
    try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    try runtime.apply(.open(url: "https://b.example/", isPrivate: false, fromAnotherApp: false), nowMs: 2)
    try runtime.apply(.open(url: "https://c.example/", isPrivate: true, fromAnotherApp: false), nowMs: 3)
    let tabs = source.snapshot.tabs
    #expect(Set(tabs.filter { !$0.isPrivate }.map(\.url)) == ["https://a.example/", "https://b.example/"])
    #expect(tabs.filter(\.isPrivate).count == 1)
    let first = try #require(tabs.first { $0.url == "https://a.example/" })
    let second = try #require(tabs.first { $0.url == "https://b.example/" })
    #expect(source.perform(.move(id: second.id, before: first.id)))
    #expect(runtime.tabsSnapshot().tabs.filter { !$0.isPrivate }.map(\.url) == ["https://b.example/", "https://a.example/"])
    #expect(first.host == "a.example")
    _ = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: second.id, navigationId: 1, url: "https://xn--bcher-kva.example/", title: "Bücher", faviconUrl: nil, transition: .link,
        canGoBack: false, canGoForward: false, committedMs: 4))
    let renamed = try #require(source.snapshot.tabs.first { $0.id == second.id })
    #expect(renamed.title == "Bücher")
    #expect(renamed.host == "bücher.example")
    #expect(source.perform(.close(ids: [first.id])))
    #expect(!source.snapshot.tabs.contains { $0.id == first.id })
    #expect(source.snapshot.canReopen)
    #expect(source.perform(.reopenLastClosed))
    #expect(source.snapshot.tabs.contains { $0.url == "https://a.example/" })
    #expect(source.perform(.closeAllPrivate))
    #expect(!source.snapshot.tabs.contains { $0.isPrivate })
    await runtime.close()
  }

  @Test("History pages by day and deletes visits")
  func history() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let now = Date().unixMilliseconds
    let tabId = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: now).selectedId)
    for (index, url) in ["https://a.example/", "https://b.example/", "https://c.example/"].enumerated() {
      _ = try await runtime.commitNavigation(
        CoreNavigationCommit(
          tabId: tabId, navigationId: UInt64(index + 1), url: url, title: url, faviconUrl: nil, transition: .link, canGoBack: index > 0,
          canGoForward: false, committedMs: now - Int64(index) * 1000))
    }
    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    let visits = try await library.history(query: "")
    #expect(visits.count == 3)
    let filtered = try await library.history(query: "b.example")
    #expect(filtered.map(\.url) == ["https://b.example/"])
    try await library.deleteVisits(ids: filtered.map(\.id))
    #expect(try await library.history(query: "").map(\.url).sorted() == ["https://a.example/", "https://c.example/"])
    await runtime.close()
  }

  @Test("Settings round trip through the core with value conversions")
  func settings() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let keys = SettingsBridge.coreKeys(client.settings)
    #expect(keys[.autoArchiveInterval] != nil)
    #expect(keys[.searchEngine] != nil)
    let popOut = try #require(keys[.autoPictureInPicture])
    #expect(SettingsBridge.appValue(client.settings.get(key: popOut), for: .autoPictureInPicture) == .bool(true))
    try client.settings.set(key: popOut, value: .bool(false))
    #expect(SettingsBridge.appValue(client.settings.get(key: popOut), for: .autoPictureInPicture) == .bool(false))
    let keepsPlaying = try #require(keys[.keepsPlaying])
    #expect(SettingsBridge.appValue(client.settings.get(key: keepsPlaying), for: .keepsPlaying) == .bool(true))
    let media = try #require(keys[.mediaSkipSeconds])
    try client.settings.set(key: media, value: try #require(SettingsBridge.coreValue(.number(30), for: .mediaSkipSeconds)))
    #expect(SettingsBridge.appValue(client.settings.get(key: media), for: .mediaSkipSeconds) == .number(30))
    let telemetry = try #require(keys[.telemetrySharing])
    try client.settings.set(key: telemetry, value: try #require(SettingsBridge.coreValue(.bool(true), for: .telemetrySharing)))
    #expect(SettingsBridge.appValue(client.settings.get(key: telemetry), for: .telemetrySharing) == .bool(true))
    await runtime.close()
  }

  @Test("A sync folder and local store keep data inside their roots")
  func syncStorage() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let folder = CoordinatedSyncFolder(root: scratch.root.appending(path: "folder"), securityScoped: false)
    try FileManager.default.createDirectory(at: scratch.root.appending(path: "folder"), withIntermediateDirectories: true)
    try folder.createDirectory(path: "devices")
    try folder.write(path: "devices/one.nns", bytes: Data("hello".utf8))
    #expect(try folder.read(path: "devices/one.nns", maxBytes: 64) == Data("hello".utf8))
    #expect(try folder.list(path: "devices").map(\.name) == ["one.nns"])
    #expect(throws: (any Error).self) { try folder.read(path: "devices/one.nns", maxBytes: 2) }
    #expect(throws: (any Error).self) { try folder.read(path: "../escape", maxBytes: 64) }
    try folder.remove(path: "devices/one.nns")
    #expect(throws: (any Error).self) { try folder.remove(path: "devices/one.nns") }

    let store = ProtectedLocalStore(directory: scratch.root.appending(path: "local"))
    #expect(try store.read(file: .state) == nil)
    try store.write(file: .state, bytes: Data([1, 2, 3]))
    #expect(try store.read(file: .state) == Data([1, 2, 3]))
    try store.setAside(file: .state, reason: "damaged")
    #expect(try store.read(file: .state) == nil)
    #expect(throws: (any Error).self) { try store.setAside(file: .journal, reason: "../bad") }

    let pairings = SyncPairingStore(directory: scratch.root.appending(path: "pairing"))
    #expect(pairings.load() == nil)
    let pairing = SyncPairing(deviceId: "dev-1", deviceName: "Phone", folderBookmark: Data([9]), folderName: "Ardia", folderIdentity: "abc")
    try pairings.save(pairing)
    #expect(pairings.load() == pairing)
    pairings.remove()
    #expect(pairings.load() == nil)
  }
}

@Suite("Adapter rules with fakes")
struct AdapterRuleTests {
  @Test("A resync supersedes tab changes and the newest revision wins")
  func coalescing() {
    var coalescer = EventCoalescer()
    coalescer.add(.tabsChanged(revision: 3))
    coalescer.add(.tabsChanged(revision: 5))
    #expect(coalescer.drain() == [.tabsChanged(revision: 5)])
    coalescer.add(.tabsChanged(revision: 6))
    coalescer.add(.resync)
    #expect(coalescer.drain().first == .resync)
    #expect(coalescer.drain().isEmpty)
  }

  @Test("Sync folder paths reject escapes", arguments: ["/abs", "../up", "a/../b", "a//b", "./a", "a/."])
  func unsafePaths(path: String) {
    #expect(!CoordinatedSyncFolder.isSafe(path))
  }

  @Test("Sync folder paths accept plain relative names", arguments: ["", "devices", "devices/one.nns", "a-b_c/d.e"])
  func safePaths(path: String) {
    #expect(CoordinatedSyncFolder.isSafe(path))
  }

  @Test("Only plain codes are logged in public")
  func logCodes() {
    #expect(CoreLogBridge.isPlainCode("store.open"))
    #expect(!CoreLogBridge.isPlainCode("https://example.com/secret"))
    #expect(!CoreLogBridge.isPlainCode("Title With Spaces"))
    #expect(!CoreLogBridge.isPlainCode(String(repeating: "a", count: 65)))
  }

  @Test("Setting conversions refuse values the core would reject")
  func settingConversions() {
    #expect(SettingsBridge.coreValue(.number(12), for: .mediaSkipSeconds) == nil)
    #expect(SettingsBridge.coreValue(.number(.nan), for: .autoArchiveInterval) == nil)
    #expect(SettingsBridge.appValue(.text("off"), for: .telemetrySharing) == .bool(false))
    #expect(SettingsBridge.hosts(SettingsBridge.hostsValue(["a.example", "b.example"])) == ["a.example", "b.example"])
    #expect(SettingsBridge.hosts(.text("not json")) == [])
  }

  @Test("Errors become short messages with no codes", arguments: [
    ArdiaShell.CoreError.storage(code: .full), .storage(code: .corrupt), .sync(code: .wrongPhrase), .cancelled, .internal(code: "x9"),
  ])
  func messages(error: ArdiaShell.CoreError) {
    let text = UserMessage.text(for: error)
    #expect(!text.isEmpty)
    #expect(text.count < 80)
    #expect(text.rangeOfCharacter(from: .decimalDigits) == nil)
  }

  @Test("Downloads in private tabs are never recorded and progress is throttled")
  func downloads() {
    var uptime: TimeInterval = 100
    let recorder = DownloadRecorder(runtime: CoreRuntime(), forwardingTo: nil, uptime: { uptime })
    let id = UUID()
    func record(isPrivate: Bool, phase: DownloadCenter.Item.Phase = .running) -> DownloadRecord? {
      recorder.record(id: id, name: "../report.pdf", isPrivate: isPrivate, startedAt: 90, received: 10, expected: 100, phase: phase, site: "javascript:x")
    }
    #expect(record(isPrivate: true) == nil)
    let first = record(isPrivate: false)
    #expect(first?.state == .running)
    #expect(first?.sourceUrl == "")
    #expect(first?.fileName.contains("/") == false)
    uptime += 0.5
    #expect(record(isPrivate: false) == nil)
    #expect(record(isPrivate: false, phase: .failed(.cancelled))?.state == .cancelled)
    uptime += 3
    #expect(record(isPrivate: false) == nil)
  }

  @Test("A late progress write never lands after the download finished")
  func downloadWritesKeepTheirOrder() async throws {
    let written = WrittenDownloads()
    var uptime: TimeInterval = 100
    let recorder = DownloadRecorder(
      runtime: CoreRuntime(), forwardingTo: nil, uptime: { uptime }, wallClock: { .now },
      write: { record in
        if record.state == .running { try? await Task.sleep(for: .milliseconds(50)) }
        await written.append(record.state)
      })
    let id = UUID()
    let destination = URL(filePath: "/tmp/report.pdf")
    func item(_ phase: DownloadCenter.Item.Phase, received: Int64) -> DownloadCenter.Item {
      var item = DownloadCenter.Item(id: id, name: "report.pdf", isPrivate: false, startedAt: 90, site: "https://example.com/")
      item.received = received
      item.expected = 100
      item.phase = phase
      return item
    }
    recorder.downloadChanged(item(.running, received: 10))
    uptime += 3
    recorder.downloadChanged(item(.running, received: 90))
    recorder.downloadChanged(item(.finished(destination), received: 100))
    uptime += 3
    recorder.downloadChanged(item(.running, received: 100))
    for _ in 0..<100 where await written.states.count < 3 {
      try await Task.sleep(for: .milliseconds(10))
    }
    try await Task.sleep(for: .milliseconds(100))
    #expect(await written.states == [.running, .running, .finished])
  }

  @Test("Copy Link from the page menu keeps a private page on this device and confirms only in the menu")
  func pageMenuCopyLink() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let suite = "ardia-page-menu-\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    let model = AppModel(core: runtime)
    let sites = SiteStore(defaults: defaults)
    var copied: [(url: URL, isPrivate: Bool)] = []
    let source = LivePageMenuSource(
      model: model, runtime: runtime, sync: SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone"),
      currentSpace: { nil }, web: WebSession(), sites: sites,
      nightShade: NightShadeController(sites: sites, globalMode: { .disabled }, webViews: { [] }),
      translation: TranslationPreferences(runtime: nil, defaults: defaults),
      copyLink: { copied.append(($0, $1)) })
    for (url, isPrivate) in [("https://open.example/", false), ("https://private.example/", true)] {
      try runtime.apply(.open(url: url, isPrivate: isPrivate, fromAnotherApp: false), nowMs: Date().unixMilliseconds)
      model.refreshTabs()
      source.perform(.copyLink)
    }
    #expect(copied.map(\.url.absoluteString) == ["https://open.example/", "https://private.example/"])
    #expect(copied.map(\.isPrivate) == [false, true])
    #expect(model.toasts.current == nil)
    await runtime.close()
  }
}

actor WrittenDownloads {
  var states: [ArdiaMobile.DownloadState] = []

  func append(_ state: ArdiaMobile.DownloadState) {
    states.append(state)
  }
}
