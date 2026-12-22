import ArdiaCoreKit
import ArdiaDeck
import ArdiaLibrary
import ArdiaSettings
import ArdiaShell
@testable import ArdiaWeb
import Foundation
import Testing
import UIKit
import WebKit
@testable import ArdiaRuntime

@Suite("Adapters over the real core", .timeLimit(.minutes(1)))
struct AdapterTests {
  @Test func livePageFollowsTheCurrentLayout() {
    let web = WebSession(
      snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let core = CoreTab(id: "video", url: "", title: "", isPrivate: true, lastActiveMs: 1)
    let phone = UUID()
    let duo = UUID()
    let page = web.show(core, owner: phone).state
    web.parkLive(owner: phone)
    #expect(!page.isLive)
    web.show(core, owner: duo)
    page.zap = ElementZapSession()
    web.parkLive()
    web.parkLive(owner: phone)
    #expect(page.isLive)
    #expect(page.isZapping)
    web.parkLive(owner: duo)
    #expect(!page.isLive)
    #expect(!page.isZapping)
    web.show(core, owner: phone)
    #expect(page.isLive)
  }

  @Test("The deck lists open tabs, closes one with undo and moves tabs")
  func deck() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let model = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] })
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

  @Test("Undoing a close from another Space returns the deck to the restored tab's Space")
  func undoAcrossSpaces() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let model = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] })
    _ = try client.tabs.setSpaces(spaces: TabSpaces(current: nil, defaultId: "home", known: ["home", "work"]))
    let open = { (url: String, space: String, now: Int64) throws -> String? in
      let request = OpenRequest(
        url: url, title: nil, origin: .typed, isPrivate: false, after: nil, selecting: true, spaceId: space, received: nil, pinnedKey: nil)
      return try runtime.applyMobile(.open(request: request), nowMs: now).opened?.id
    }
    let home = try #require(try open("https://home.example/", "home", 1))
    let work = try #require(try open("https://work.example/", "work", 2))
    model.refreshTabs()
    #expect(source.snapshot.currentSpaceId == "home")
    #expect(source.perform(.close(ids: [home])))
    #expect(source.perform(.selectSpace(id: "work")))
    #expect(source.snapshot.tabs(on: .normal).map(\.id) == [work])

    #expect(source.perform(.reopenLastClosed))
    #expect(source.snapshot.currentSpaceId == "home")
    #expect(source.snapshot.tabs(on: .normal).contains { $0.id == home })
    #expect(source.snapshot.selectedId == home)
    await runtime.close()
  }

  @Test("Keyboard undo of a close across Spaces opens the selected tab in the Space the deck shows")
  func keyboardUndoAcrossSpaces() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let model = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] })
    let keys = BrowserKeyCommands(controller: DeckController(app: model, source: source))
    _ = try client.tabs.setSpaces(spaces: TabSpaces(current: nil, defaultId: "home", known: ["home", "work"]))
    let open = { (url: String, space: String, now: Int64) throws -> String? in
      let request = OpenRequest(
        url: url, title: nil, origin: .typed, isPrivate: false, after: nil, selecting: true, spaceId: space, received: nil, pinnedKey: nil)
      return try runtime.applyMobile(.open(request: request), nowMs: now).opened?.id
    }
    let work = try #require(try open("https://work.example/", "work", 1))
    let home = try #require(try open("https://home.example/", "home", 2))
    model.refreshTabs()
    #expect(source.snapshot.tabs.filter { [home, work].contains($0.id) }.map(\.id) == [work, home])
    #expect(source.perform(.close(ids: [home, work])))
    #expect(source.perform(.selectSpace(id: "work")))
    model.refreshTabs()

    keys.perform(.reopenClosedTab)
    let shown = source.snapshot
    #expect(shown.currentSpaceId == "home")
    #expect(model.tabs.selectedId == home)
    let selected = try #require(shown.tabs.first { $0.id == model.tabs.selectedId })
    #expect(selected.spaceId == shown.currentSpaceId)
    await runtime.close()
  }

  @Test("Close Duplicates keeps the copy in use and closes the others")
  func closeDuplicatesKeepsTheCopyInUse() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let model = AppModel(core: runtime)
    var inUse: Set<String> = []
    let source = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { inUse })
    let open = { (url: String, now: Int64) throws -> String in
      let request = OpenRequest(
        url: url, title: nil, origin: .typed, isPrivate: false, after: nil, selecting: true, spaceId: nil, received: nil, pinnedKey: nil)
      return try #require(try runtime.applyMobile(.open(request: request), nowMs: now).opened?.id)
    }
    let playing = try open("https://same.example/", 1)
    let idle = try open("https://same.example/", 2)
    _ = try open("https://other.example/", 3)
    #expect(source.duplicateTabIDs() == [playing])
    inUse = [playing]
    #expect(source.duplicateTabIDs() == [idle])
    #expect(source.closeDuplicates() == [idle])
    await runtime.close()
  }

  @Test("Moving a tab to a Space succeeds only when the tab lands there")
  func moveToSpaceReportsTheStoredOutcome() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let model = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] })
    let id = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)
    #expect(source.perform(.moveToSpace(id: id, spaceId: "work")))
    #expect(runtime.tabsSnapshot().tabs.first { $0.id == id }?.spaceId == "work")
    #expect(source.perform(.close(ids: [id])))
    #expect(!source.perform(.moveToSpace(id: id, spaceId: "home")))
    #expect(!source.perform(.moveToSpace(id: "missing", spaceId: "work")))
    await runtime.close()
  }

  @Test("The cached deck matches a fresh read after public navigation, private navigation and an external close")
  func deckNavigation() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let model = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] })
    try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    try runtime.apply(.open(url: "https://private.example/", isPrivate: true, fromAnotherApp: false), nowMs: 2)
    let initial = source.snapshot
    let tab = try #require(initial.tabs.first { !$0.isPrivate })
    let privateTab = try #require(initial.tabs.first { $0.isPrivate })
    #expect(source.fullReads == 1)
    var events = runtime.mobileEvents().makeAsyncIterator()

    let commit = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: tab.id, navigationId: 1, url: "https://next.example/page", title: "Next", faviconUrl: nil, transition: .link,
        canGoBack: true, canGoForward: false, committedMs: 3))
    let change = await tabsChange(at: commit.revision, in: &events) ?? nil
    #expect(change?.upserted.map(\.id) == [tab.id])
    let patched = source.snapshot
    #expect(source.fullReads == 1)
    #expect(patched == LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] }).snapshot)
    let updated = try #require(patched.tabs.first { $0.id == tab.id })
    #expect(updated.title == "Next")
    #expect(updated.url == "https://next.example/page")
    #expect(updated.host == "next.example")

    let privateCommit = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: privateTab.id, navigationId: 1, url: "https://private.example/next", title: "Private", faviconUrl: nil, transition: .link,
        canGoBack: true, canGoForward: false, committedMs: 4))
    let privateChange = await tabsChange(at: privateCommit.revision, in: &events)
    #expect(privateChange == .some(nil))
    #expect(source.snapshot == LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] }).snapshot)
    #expect(source.fullReads == 2)

    let closed = try client.tabs.apply(action: .close(id: tab.id), nowMs: 5)
    let closeChange = await tabsChange(at: closed.revision, in: &events)
    #expect(closeChange == .some(nil))
    #expect(source.snapshot == LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [] }).snapshot)
    #expect(source.fullReads == 3)
    await runtime.close()
  }

  private func tabsChange(at revision: UInt64, in events: inout AsyncStream<MobileEvent>.Iterator) async -> TabsChange?? {
    while let event = await events.next(isolation: #isolation) {
      if case .tabsChanged(revision, let change) = event { return change }
    }
    return nil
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

  @Test("Private downloads stay out of the store and regular library yet remain previewable, retryable and removable in Incognito until it ends")
  func privateDownloadsInApp() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let downloads = scratch.root.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = scratch.root.appending(path: "PrivateDownloads", directoryHint: .isDirectory)
    let source = scratch.root.appending(path: "secret.pdf")
    try Data(count: 2048).write(to: source)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    let recorder = DownloadRecorder(runtime: runtime, forwardingTo: nil)
    center.observer = recorder
    let model = AppModel(core: runtime)
    let regularTabID = try #require(try runtime.apply(.open(url: "https://regular.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)
    let privateTabID = try #require(try runtime.apply(.open(url: "https://private.example/", isPrivate: true, fromAnotherApp: false), nowMs: 2).selectedId)
    model.refreshTabs()
    let library = LiveLibrarySource(
      runtime: runtime,
      downloadsDirectory: downloads,
      actions: LibraryActions(
        cancelDownload: { center.cancel(activityID: $0) },
        retryDownload: { _ in },
        retryPrivateDownload: { LiveLibrarySource.retryPrivateDownload($0, model: model, downloads: center) },
        spaces: { SpacesState(sync: .off) },
        privateDownloads: { LiveLibrarySource.privateItems(from: center, showingPrivate: model.isShowingPrivate) },
        removePrivateDownloads: { LiveLibrarySource.removePrivateDownloads($0, showingPrivate: model.isShowingPrivate, from: center) }
      )
    )
    let persistedOnly = LiveLibrarySource(runtime: runtime, downloadsDirectory: downloads, actions: .none)
    let webView = WKWebView(frame: .zero, configuration: WKWebViewConfiguration())
    let first = await webView.startDownload(using: URLRequest(url: source))
    center.track(first, isPrivate: true)
    let firstID = try #require(center.items.first?.id)
    let response = URLResponse(url: source, mimeType: "application/pdf", expectedContentLength: 2048, textEncodingName: nil)
    let firstTarget = try #require(await center.download(first, decideDestinationUsing: response, suggestedFilename: "secret.pdf"))
    try Data(count: 2048).write(to: firstTarget)
    center.downloadDidFinish(first)

    model.isIncognito = false
    #expect(model.selectTab(id: regularTabID))
    #expect(!model.isShowingPrivate)
    #expect(try await library.downloads().isEmpty)
    try await library.removeDownloads(ids: [firstID.uuidString.lowercased()])
    #expect(FileManager.default.fileExists(atPath: firstTarget.path(percentEncoded: false)))

    #expect(LiveNotifications.enterPrivateContext(model))
    #expect(model.isShowingPrivate)
    #expect(model.selectedTab?.id == privateTabID)

    let listed = try await library.downloads()
    #expect(listed.count == 1)
    #expect(listed.first?.id == firstID.uuidString.lowercased())
    #expect(listed.first?.state == .finished)
    #expect(listed.first?.fileURL == firstTarget.resolvingSymlinksInPath().standardizedFileURL)
    #expect(try await persistedOnly.downloads().isEmpty)
    #expect(LiveNotifications.finishedFile(for: firstID, in: center) == firstTarget.resolvingSymlinksInPath().standardizedFileURL)
    #expect(LiveNotifications.finishedFile(for: firstID, in: center, allowPrivate: false) == nil)

    try await library.removeDownloads(ids: [firstID.uuidString.lowercased()])
    #expect(try await library.downloads().isEmpty)
    #expect(LiveNotifications.finishedFile(for: firstID, in: center) == nil)
    #expect(!FileManager.default.fileExists(atPath: firstTarget.path(percentEncoded: false)))

    let second = await webView.startDownload(using: URLRequest(url: source))
    center.track(second, isPrivate: true)
    let secondID = try #require(center.items.first?.id)
    let secondTarget = try #require(await center.download(second, decideDestinationUsing: response, suggestedFilename: "second.pdf"))
    try Data(count: 2048).write(to: secondTarget)
    center.downloadDidFinish(second)
    #expect(try await library.downloads().map(\.id) == [secondID.uuidString.lowercased()])

    let failed = await webView.startDownload(using: URLRequest(url: source))
    center.track(failed, isPrivate: true)
    let failedID = try #require(center.items.last?.id)
    let remote = try #require(URL(string: "https://downloads.example/retry.pdf"))
    let remoteResponse = URLResponse(url: remote, mimeType: "application/pdf", expectedContentLength: 2048, textEncodingName: nil)
    _ = await center.download(failed, decideDestinationUsing: remoteResponse, suggestedFilename: "retry.pdf")
    center.download(failed, didFailWithError: URLError(.notConnectedToInternet), resumeData: nil)

    model.isIncognito = false
    #expect(model.selectTab(id: regularTabID))
    #expect(!model.isShowingPrivate)
    #expect(try await library.downloads().isEmpty)
    await #expect(throws: LibraryProblem.unavailable) {
      try await library.retryDownload(id: failedID.uuidString.lowercased())
    }

    #expect(model.selectTab(id: privateTabID))
    #expect(model.isShowingPrivate)
    let listedWithFailed = try await library.downloads()
    #expect(listedWithFailed.first(where: { $0.id == failedID.uuidString.lowercased() })?.state == .failed)
    try await library.retryDownload(id: failedID.uuidString.lowercased())
    #expect(model.isIncognito)
    #expect(model.tabs.tabs.contains { $0.isPrivate && $0.url == remote.absoluteString })
    #expect(!model.tabs.tabs.contains { !$0.isPrivate && $0.url == remote.absoluteString })

    _ = try runtime.applyMobile(.closeAllPrivate, nowMs: 3)
    model.isIncognito = false
    model.refreshTabs()
    #expect(!LiveNotifications.enterPrivateContext(model))
    center.forgetPrivate()
    #expect(try await library.downloads().isEmpty)
    #expect(LiveNotifications.finishedFile(for: secondID, in: center) == nil)
    #expect(!FileManager.default.fileExists(atPath: secondTarget.path(percentEncoded: false)))
    await #expect(throws: LibraryProblem.unavailable) {
      try await library.retryDownload(id: failedID.uuidString.lowercased())
    }
    await center.waitForCleanup()
    await runtime.close()
  }
}

@Suite("Adapter rules with fakes")
struct AdapterRuleTests {
  private func deckTab(_ id: String, page: String, position: Double = 1, lastActiveMs: Int64 = 1) -> MobileTab {
    MobileTab(
      id: id, url: "https://\(page).example/", title: page, createdMs: 1, lastActiveMs: lastActiveMs, archivedAtMs: nil,
      position: position, spaceId: "unknown", faviconUrl: nil, themeColor: nil, snapshotFile: nil, origin: .typed,
      receivedKey: nil, receivedFromDevice: nil, pinnedKey: nil, isPrivate: false)
  }

  private func deckChange(
    _ tab: MobileTab, revision: UInt64 = 2, selectedId: String = "a", removedIds: [String] = [], opened: MobileTab? = nil
  ) -> TabsChange {
    TabsChange(
      revision: revision, opened: opened, reopenedIds: [], endedPageIds: [], selectedId: selectedId, upserted: [tab],
      removedIds: removedIds, clearArchived: false, archivedCount: 1, canReopen: true, spaces: nil)
  }

  @Test("Consecutive navigations preserve deck order and the resolved space")
  func patchDeck() throws {
    let order = [deckTab("b", page: "second", position: 2), deckTab("a", page: "first")]
    var snapshot = DeckSnapshot(tabs: order.map { LiveDeckSource.tab($0, host: "original") }, selectedId: "a")
    snapshot.tabs[1].spaceId = "default"
    let next = deckTab("a", page: "next")
    let last = deckTab("a", page: "last")
    let change = deckChange(next)
    func host(_ url: String) -> String { URL(string: url)?.host() ?? "" }
    let patched = try #require(LiveDeckSource.patch(order: order, snapshot: snapshot, revision: 1, changes: [change], host: host))
    #expect(patched.order == [order[0], next])
    #expect(patched.snapshot.tabs[0] == snapshot.tabs[0])
    #expect(patched.snapshot.tabs[1].title == "next")
    #expect(patched.snapshot.tabs[1].url == next.url)
    #expect(patched.snapshot.tabs[1].host == "next.example")
    #expect(patched.snapshot.tabs[1].spaceId == "default")
    #expect(patched.snapshot.canReopen)

    let changes = [change, deckChange(last, revision: 3)]
    let chained = try #require(LiveDeckSource.patch(order: order, snapshot: snapshot, revision: 1, changes: changes, host: host))
    #expect(chained.order == [order[0], last])
    #expect(chained.snapshot.tabs.map(\.title) == ["second", "last"])
  }

  @Test("The deck rejects gaps and changes that could alter its membership, selection or order")
  func rejectDeckChanges() {
    let order = [deckTab("b", page: "second", position: 2), deckTab("a", page: "first")]
    let snapshot = DeckSnapshot(tabs: order.map { LiveDeckSource.tab($0, host: "original") }, selectedId: "a")
    let next = deckTab("a", page: "next")
    let unknown = deckTab("c", page: "third")
    for change in [
      deckChange(next, revision: 3), deckChange(next, selectedId: "b"), deckChange(next, removedIds: ["b"]),
      deckChange(next, opened: unknown), deckChange(deckTab("a", page: "next", lastActiveMs: 2)),
      deckChange(deckTab("a", page: "next", position: 3)), deckChange(unknown),
    ] {
      let result = LiveDeckSource.patch(order: order, snapshot: snapshot, revision: 1, changes: [change], host: { $0 })
      #expect(result == nil)
    }
  }

  @Test("A resync supersedes tab changes and the newest revision wins")
  func coalescing() {
    var coalescer = EventCoalescer()
    coalescer.add(.tabsChanged(revision: 3))
    coalescer.add(.tabsChanged(revision: 5))
    #expect(coalescer.drain() == [.tabsChanged(revision: 5)])
    coalescer.add(.iconsUnlisted)
    coalescer.add(.iconsUnlisted)
    #expect(coalescer.drain() == [.iconsUnlisted])
    #expect(CoreMapping.event(.spacesChanged) == .spacesChanged)
    coalescer.add(.spacesChanged)
    coalescer.add(.spacesChanged)
    #expect(coalescer.drain() == [.spacesChanged])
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
    ArdiaShell.CoreError.storage(code: .full), .storage(code: .corrupt), .storage(code: .changeDropped), .sync(code: .wrongPhrase), .cancelled, .internal(code: "x9"),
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

  @Test("Expanding the bar resets travel and programmatic jumps preserve the folded or expanded state")
  func toolbarScrollAnchor() throws {
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "toolbar", isPrivate: true, url: nil, title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let view = try #require(tab.webView)
    view.frame = CGRect(x: 0, y: 0, width: 390, height: 800)
    view.layoutIfNeeded()
    let scroll = view.scrollView
    scroll.delegate = nil
    scroll.contentInset.top = 60
    scroll.contentSize = CGSize(width: 390, height: 8268)

    func jumpTo(_ y: CGFloat) -> ArdiaWeb.ScrollDirection {
      scroll.contentOffset.y = y
      tab.scrollViewDidScroll(scroll)
      return tab.state.scrollDirection
    }

    func scrollTo(_ y: CGFloat) -> ArdiaWeb.ScrollDirection {
      scroll.contentOffset.y = y
      tab.updateScrollDirection(in: scroll, velocity: 0)
      return tab.state.scrollDirection
    }

    #expect(scrollTo(500) == .down)
    tab.expandBar()
    #expect(tab.state.scrollDirection == .up)
    #expect(scrollTo(495) == .up)
    #expect(scrollTo(519) == .up)
    #expect(scrollTo(520) == .down)

    try #require(!scroll.isTracking && !scroll.isDecelerating)
    #expect(jumpTo(10) == .down)
    #expect(scrollTo(10 - 24) == .down)
    #expect(scrollTo(10 - 25) == .up)

    let saved: CGFloat = 2987
    #expect(jumpTo(saved - 25) == .up)
    #expect(scrollTo(saved - 1) == .up)
    #expect(scrollTo(saved) == .down)
    tab.expandBar()
    #expect(jumpTo(1786) == .up)
    #expect(scrollTo(1786 + 25) == .down)

    tab.expandBar()
    #expect(jumpTo(saved) == .up)
    #expect(scrollTo(saved - 5) == .up)
    let growth: CGFloat = 320
    scroll.contentSize.height += growth
    let compensated = saved - 5 + growth
    #expect(jumpTo(compensated) == .up)
    #expect(scrollTo(compensated - 5) == .up)
    #expect(scrollTo(compensated - 5 + 25) == .down)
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

  @Test("Transient folder unavailability maps to notConnected while a missing folder stays folderUnreadable")
  func syncFolderErrorMapping() throws {
    #expect(CoreMapping.sync(.folderUnavailable) == .notConnected)
    #expect(CoreMapping.sync(.folderMissing) == .folderUnreadable)
    let scratch = try Scratch()
    defer { scratch.remove() }
    let bookmark = try scratch.root.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil)
    let resolved = try #require(SyncPairing.resolveBookmark(bookmark))
    #expect(resolved.resolvingSymlinksInPath().standardizedFileURL == scratch.root.resolvingSymlinksInPath().standardizedFileURL)
  }
}

actor WrittenDownloads {
  var states: [ArdiaMobile.DownloadState] = []

  func append(_ state: ArdiaMobile.DownloadState) {
    states.append(state)
  }
}
