import ArdiaCoreKit
import ArdiaLibrary
@testable import ArdiaRuntime
import ArdiaShell
import Foundation
import Testing

@Suite("Core runtime against the real core", .timeLimit(.minutes(1)))
struct CoreRuntimeTests {
  @Test("A first launch opens an empty store and announces a resync")
  func firstLaunch() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let runtime = CoreRuntime(rulesCacheFile: scratch.rulesCache)
    var startup = runtime.events().makeAsyncIterator()
    let report = await runtime.open(paths: scratch.paths)
    try #require(report.phase == .open)
    #expect(report.legacy == .nothingToImport)
    #expect(runtime.tabsSnapshot().tabs.isEmpty)
    #expect(await startup.next() == .resync)
    #expect(await startup.next() == .outboxWaiting(count: 0))
    var events = runtime.events().makeAsyncIterator()
    #expect(await events.next() == .resync)
    await runtime.close()
    #expect(await events.next() == nil)
  }

  @Test("Closing cancels the pending batch and prevents late events from scheduling another")
  func closeCancelsFlush() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let runtime = CoreRuntime(flushDelay: .seconds(60), rulesCacheFile: scratch.rulesCache)
    let report = await runtime.open(paths: scratch.paths)
    try #require(report.phase == .open)
    var events = runtime.events().makeAsyncIterator()
    #expect(await events.next() == .resync)
    runtime.receive(.outboxWaiting(count: 1))
    let pending = try #require(runtime.pendingFlush)
    await runtime.close()
    #expect(pending.isCancelled)
    runtime.receive(.outboxWaiting(count: 2))
    #expect(runtime.pendingFlush == nil)
    #expect(await events.next() == nil)
  }

  @Test("Calls made before the core opens wait or report busy instead of crashing")
  func beforeOpen() async throws {
    let runtime = CoreRuntime()
    #expect(runtime.tabsSnapshot() == .empty)
    #expect(throws: ArdiaShell.CoreError.storage(code: .busy)) {
      try runtime.apply(.open(url: "https://example.com/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    }
    try await runtime.checkpoint()
    await runtime.close()
    #expect(await runtime.openedClient() == nil)
  }

  @Test("Opening tabs coalesces the core's events into one change")
  func coalescedEvents() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    var events = runtime.events().makeAsyncIterator()
    #expect(await events.next() == .resync)
    let first = try runtime.apply(.open(url: "https://example.com/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let second = try runtime.apply(.open(url: "https://example.org/", isPrivate: false, fromAnotherApp: false), nowMs: 2)
    #expect(first.tabs.count == 1)
    #expect(second.tabs.map(\.url) == ["https://example.com/", "https://example.org/"])
    var revisions: [UInt64] = []
    while let event = await events.next() {
      guard case .tabsChanged(let revision) = event else { continue }
      revisions.append(revision)
      if revision >= second.revision { break }
    }
    #expect(revisions.last == second.revision)
    #expect(revisions.count <= 2)
    await runtime.close()
  }

  @Test("Tabs, the selection and history survive a relaunch")
  func relaunch() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let opened = try runtime.apply(.open(url: "https://example.com/", isPrivate: false, fromAnotherApp: false), nowMs: 10)
    let tabId = try #require(opened.selectedId)
    let outcome = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: tabId, navigationId: 1, url: "https://example.com/a", title: "Example A", faviconUrl: nil, transition: .typed,
        canGoBack: false, canGoForward: false, committedMs: Date().unixMilliseconds))
    #expect(outcome.tabChanged)
    try runtime.apply(.open(url: "https://incognito.example/", isPrivate: true, fromAnotherApp: false), nowMs: 30)
    try await runtime.checkpoint()
    await runtime.close()

    let (again, report) = await scratch.openRuntime()
    #expect(report.legacy == .nothingToImport)
    let snapshot = again.tabsSnapshot()
    #expect(snapshot.tabs.map(\.url) == ["https://example.com/a"])
    #expect(snapshot.tabs.first?.title == "Example A")
    #expect(snapshot.tabs.allSatisfy { !$0.isPrivate })
    let library = LiveLibrarySource(runtime: again, downloadsDirectory: nil, actions: .none)
    let visits = try await library.history(query: "")
    #expect(visits.map(\.url) == ["https://example.com/a"])
    await again.close()
  }

  @Test("Typed data and javascript addresses are refused, page links pass unchanged")
  func linkGate() throws {
    let runtime = CoreRuntime()
    #expect(throws: ArdiaShell.CoreError.self) { try runtime.validateExternalUrl("javascript:alert(1)", source: .typed) }
    #expect(throws: ArdiaShell.CoreError.self) { try runtime.validateExternalUrl("data:text/html,hi", source: .pasted) }
    let page = try runtime.validateExternalUrl("https://example.com/path?q=1", source: .page)
    #expect(page.url == "https://example.com/path?q=1")
    #expect(page.kind == .web)
    #expect(runtime.displayUrl("https://www.example.com/a").host.contains("example.com"))
  }

  @Test("Navigation commits record one visit and later title updates amend it")
  func navigationCommits() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let tabId = try #require(try runtime.apply(.open(url: "https://example.com/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)
    let commit = CoreNavigationCommit(
      tabId: tabId, navigationId: 7, url: "https://example.com/", title: "", faviconUrl: nil, transition: .link, canGoBack: false,
      canGoForward: false, committedMs: 5)
    _ = try await runtime.commitNavigation(commit)
    var titled = commit
    titled.title = "Example"
    _ = try await runtime.commitNavigation(titled)
    let repeated = try await runtime.commitNavigation(titled)
    #expect(!repeated.tabChanged)
    let visits = try await LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none).history(query: "")
    #expect(visits.count == 1)
    #expect(visits.first?.title == "Example")
    await runtime.close()
  }

  @Test("Content rules compile once per list signature")
  func contentRules() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let lists = [CoreFilterList(id: "mine", source: .filters(text: "||ads.example^\n||tracker.example^\n"))]
    let first = try #require(try await runtime.contentRules(bundledDir: nil, lists: lists))
    let chunk = try #require(first.chunks().first)
    #expect(chunk.listId == "mine")
    #expect(chunk.identifier.hasPrefix(first.prefix))
    #expect(first.json(identifier: chunk.identifier)?.contains("ads") == true)
    let second = try #require(try await runtime.contentRules(bundledDir: nil, lists: lists))
    #expect(second === first)
    let changed = try #require(try await runtime.contentRules(bundledDir: nil, lists: [CoreFilterList(id: "mine", source: .filters(text: "||other.example^\n"))]))
    #expect(changed !== first)
    #expect(try await runtime.contentRules(bundledDir: nil, lists: []) == nil)
    await runtime.close()
  }

  @Test("Omnibox suggestions find visited pages and a cancelled query stops")
  func omnibox() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let now = Date().unixMilliseconds
    let tabId = try #require(try runtime.apply(.open(url: "https://swift.org/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)
    _ = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: tabId, navigationId: 1, url: "https://swift.org/", title: "Swift", faviconUrl: nil, transition: .typed, canGoBack: false,
        canGoForward: false, committedMs: now))
    _ = try runtime.apply(.close(id: tabId), nowMs: now)
    await runtime.close()
    let (reopened, report) = await scratch.openRuntime()
    try #require(report.phase == .open)
    let omnibox = LiveOmnibox(runtime: reopened)
    #expect(omnibox.classify("swift.org") == .url("https://swift.org/") || omnibox.classify("swift.org").isURL)
    let options = OmniboxSuggestOptions(limit: 8, nowMs: now)
    let result = try await omnibox.suggest("swif", options: options)
    #expect(result.items.contains { if case .page(_, let url, _, _, nil) = $0 { url == "https://swift.org/" } else { false } })
    #expect(omnibox.suggestWarm("swif", options: options) == result)
    let cancelled = Task {
      withUnsafeCurrentTask { $0?.cancel() }
      return try await omnibox.suggest("swift", options: OmniboxSuggestOptions(limit: 8, nowMs: 1))
    }
    await #expect(throws: ArdiaShell.CoreError.cancelled) { try await cancelled.value }
    await reopened.close()
    #expect(omnibox.suggestWarm("swif", options: options) == nil)
  }

  @Test("Typed tab deltas keep the cached snapshot identical to the store across mutations")
  func typedDeltasMatchSnapshot() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    let first = try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let a = try #require(first.selectedId)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(first == CoreMapping.snapshot(client.tabs.snapshot()))

    let second = try runtime.apply(.open(url: "https://b.example/", isPrivate: false, fromAnotherApp: false), nowMs: 2)
    let b = try #require(second.selectedId)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    let third = try runtime.apply(.open(url: "https://c.example/", isPrivate: false, fromAnotherApp: false), nowMs: 3)
    let c = try #require(third.selectedId)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    let selected = try runtime.apply(.select(id: a), nowMs: 4)
    #expect(selected.selectedId == a)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    _ = try runtime.applyMobile(
      .update(
        id: a,
        patch: TabPatch(url: "https://a.example/updated", title: "Updated A", faviconUrl: nil, themeColor: nil, snapshotFile: nil, pinnedKey: nil)),
      nowMs: 5)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(runtime.tabsSnapshot().selected?.title == "Updated A")

    _ = try runtime.applyMobile(.move(id: c, before: a), nowMs: 6)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(runtime.tabsSnapshot().tabs.map(\.id) == [c, a, b])

    let afterClose = try runtime.apply(.close(id: b), nowMs: 7)
    #expect(afterClose == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(runtime.cachedTabsSnapshot?.archivedCount == 1)
    #expect(runtime.cachedTabsSnapshot?.canReopen == true)

    _ = try runtime.applyMobile(.reopenLastClosed, nowMs: 8)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(runtime.cachedTabsSnapshot?.archivedCount == 0)
    #expect(runtime.cachedTabsSnapshot?.canReopen == false)
    #expect(runtime.tabsSnapshot().tabs.contains { $0.id == b })

    let withPrivate = try runtime.apply(.open(url: "https://private.example/", isPrivate: true, fromAnotherApp: false), nowMs: 9)
    let privateId = try #require(withPrivate.selectedId)
    #expect(withPrivate == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    let withoutPrivate = try runtime.apply(.close(id: privateId), nowMs: 10)
    #expect(withoutPrivate == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    await runtime.close()
  }

  @Test("Incognito tabs keep the snapshot cache and every private change refreshes it")
  func incognitoSnapshotCache() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)

    _ = try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let opened = try runtime.apply(.open(url: "https://private.example/", isPrivate: true, fromAnotherApp: false), nowMs: 2)
    let privateId = try #require(opened.selectedId)
    let served = runtime.tabsSnapshot()
    let cached = try #require(runtime.cachedTabsSnapshot)
    #expect(cached.privates.map(\.id) == [privateId])
    #expect(served == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.tabsSnapshot() == served)
    #expect(runtime.cachedTabsSnapshot == cached)

    _ = try runtime.applyMobile(
      .update(
        id: privateId,
        patch: TabPatch(url: nil, title: "Secret", faviconUrl: nil, themeColor: nil, snapshotFile: nil, pinnedKey: nil)),
      nowMs: 3)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot?.privates.first?.title == "Secret")

    _ = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: privateId, navigationId: 1, url: "https://private.example/next", title: "Next", faviconUrl: nil, transition: .link,
        canGoBack: true, canGoForward: false, committedMs: 4))
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot?.privates.first?.title == "Next")

    _ = try runtime.applyMobile(.closeAllPrivate, nowMs: 5)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot?.privates.isEmpty == true)

    _ = runtime.tabsSnapshot()
    runtime.trimMemory()
    #expect(runtime.cachedTabsSnapshot == nil)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))

    await runtime.close()
  }

  @Test("Reopening a tab from another Space patches the cached snapshot with that Space")
  func reopenAcrossSpacesPatchesCachedSpace() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let spaces = { (current: String) in TabSpaces(current: current, defaultId: "home", known: ["home", "work"]) }
    _ = try client.tabs.setSpaces(spaces: spaces("home"))
    let opened = try runtime.apply(.open(url: "https://home.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let home = try #require(opened.selectedId)
    _ = try runtime.apply(.close(id: home), nowMs: 2)
    _ = try client.tabs.setSpaces(spaces: spaces("work"))
    _ = runtime.tabsSnapshot()
    #expect(runtime.cachedTabsSnapshot?.spaces == spaces("work"))

    _ = try runtime.applyMobile(.reopenLastClosed, nowMs: 3)
    #expect(runtime.cachedTabsSnapshot?.spaces == spaces("home"))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(runtime.tabsSnapshot().selectedId == home)

    await runtime.close()
  }

  @Test("Revision gaps invalidate the cached snapshot and fall back to a full read")
  func deltaFallbackOnRevisionGap() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)

    let opened = try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let a = try #require(opened.selectedId)
    let cached = try #require(runtime.cachedTabsSnapshot)

    let firstOutOfBand = TabAction.open(
      request: OpenRequest(
        url: "https://sync-1.example/", title: nil, origin: .sync, isPrivate: false, after: nil, selecting: false, spaceId: nil, received: nil,
        pinnedKey: nil))
    _ = try client.tabs.apply(action: firstOutOfBand, nowMs: 2)
    let secondOutOfBand = TabAction.open(
      request: OpenRequest(
        url: "https://sync-2.example/", title: nil, origin: .sync, isPrivate: false, after: nil, selecting: false, spaceId: nil, received: nil,
        pinnedKey: nil))
    let skipped = try client.tabs.apply(action: secondOutOfBand, nowMs: 3)
    #expect(CoreRuntime.applyDelta(skipped, for: secondOutOfBand, to: cached) == nil)

    let recovered = try runtime.apply(.select(id: a), nowMs: 4)
    #expect(recovered == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(recovered.tabs.count == 3)
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    let thirdOutOfBand = TabAction.open(
      request: OpenRequest(
        url: "https://sync-3.example/", title: nil, origin: .sync, isPrivate: false, after: nil, selecting: false, spaceId: nil, received: nil,
        pinnedKey: nil))
    _ = try client.tabs.apply(action: thirdOutOfBand, nowMs: 5)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    await runtime.close()
  }

  @Test("The runtime returns consecutive navigation changes and stops at a revision without a change")
  func recentTabsChanges() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let opened = try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let id = try #require(opened.selectedId)
    var events = runtime.mobileEvents().makeAsyncIterator()
    let first = try await runtime.commitNavigation(navigation(id, to: "https://a.example/one", at: 2))
    let firstEvent = await tabsChange(at: first.revision, in: &events) ?? nil
    let firstChange = try #require(firstEvent)
    let second = try await runtime.commitNavigation(navigation(id, to: "https://a.example/two", at: 3))
    let secondEvent = await tabsChange(at: second.revision, in: &events) ?? nil
    let secondChange = try #require(secondEvent)
    #expect(runtime.tabsChanges(after: opened.revision, through: second.revision) == [firstChange, secondChange])

    let gap = try runtime.apply(.open(url: "https://b.example/", isPrivate: false, fromAnotherApp: false), nowMs: 4)
    let missing = await tabsChange(at: gap.revision, in: &events)
    #expect(missing == .some(nil))
    let third = try await runtime.commitNavigation(navigation(id, to: "https://a.example/three", at: 5))
    let thirdEvent = await tabsChange(at: third.revision, in: &events) ?? nil
    let thirdChange = try #require(thirdEvent)
    #expect(runtime.tabsChanges(after: second.revision, through: third.revision) == nil)
    #expect(runtime.tabsChanges(after: gap.revision, through: third.revision) == [thirdChange])
    await runtime.close()
    #expect(runtime.tabsChanges(after: gap.revision, through: third.revision) == nil)
  }

  @Test("Typed changes that arrive out of order still chain by revision once both are in")
  func outOfOrderTabsChanges() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let base = runtime.tabsRevision
    func change(_ revision: UInt64) -> TabsChange {
      TabsChange(
        revision: revision, opened: nil, reopenedIds: [], endedPageIds: [], selectedId: nil, upserted: [], removedIds: [],
        clearArchived: false, archivedCount: 0, canReopen: false, spaces: nil)
    }
    runtime.receive(.tabsChanged(revision: base + 2, change: change(base + 2)))
    #expect(runtime.tabsChanges(after: base, through: base + 2) == nil)
    #expect(runtime.tabsChanges(after: base + 1, through: base + 2) == [change(base + 2)])
    runtime.receive(.tabsChanged(revision: base + 1, change: change(base + 1)))
    #expect(runtime.tabsChanges(after: base, through: base + 2) == [change(base + 1), change(base + 2)])
    await runtime.close()
  }

  @Test("A navigation commit's event patches the cached tabs, and stale or gapped events never serve old tabs")
  func commitEventPatchesCache() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    _ = try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let b = try #require(try runtime.apply(.open(url: "https://b.example/", isPrivate: false, fromAnotherApp: false), nowMs: 2).selectedId)
    var events = runtime.mobileEvents().makeAsyncIterator()
    let outcome = try await runtime.commitNavigation(navigation(b, to: "https://b.example/next", at: 3))
    let carried = await tabsChange(at: outcome.revision, in: &events) ?? nil
    let change = try #require(carried)
    #expect(change.upserted.map(\.title) == ["Next"])
    let patched = try #require(runtime.cachedTabsSnapshot)
    #expect(patched == client.tabs.snapshot())

    runtime.receive(.tabsChanged(revision: change.revision, change: change))
    #expect(runtime.cachedTabsSnapshot == patched)
    let gapped = TabsChange(
      revision: change.revision + 2, opened: nil, reopenedIds: [], endedPageIds: [], selectedId: change.selectedId, upserted: change.upserted,
      removedIds: [], clearArchived: false, archivedCount: change.archivedCount, canReopen: change.canReopen, spaces: change.spaces)
    runtime.receive(.tabsChanged(revision: gapped.revision, change: gapped))
    #expect(runtime.cachedTabsSnapshot == nil)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))

    await runtime.close()
  }

  @Test("A public commit patches cached tabs that hold a private tab, and a private commit carries no change and forces a full read")
  func publicCommitPatchesCacheHoldingPrivateTab() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let a = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)
    let p = try #require(try runtime.apply(.open(url: "https://private.example/", isPrivate: true, fromAnotherApp: false), nowMs: 2).selectedId)
    #expect(runtime.cachedTabsSnapshot?.privates.map(\.id) == [p])
    var events = runtime.mobileEvents().makeAsyncIterator()

    let publicCommit = try await runtime.commitNavigation(navigation(a, to: "https://a.example/next", at: 3))
    let publicChange = await tabsChange(at: publicCommit.revision, in: &events) ?? nil
    #expect(publicChange?.upserted.map(\.id) == [a])
    let patched = try #require(runtime.cachedTabsSnapshot)
    #expect(patched == client.tabs.snapshot())
    #expect(patched.privates.map(\.id) == [p])

    let privateCommit = try await runtime.commitNavigation(navigation(p, to: "https://private.example/next", at: 4))
    let privateChange = await tabsChange(at: privateCommit.revision, in: &events)
    #expect(privateChange == .some(nil))
    #expect(runtime.cachedTabsSnapshot == nil)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())

    await runtime.close()
  }

  @Test("A newer change-less event ahead of an older commit's change still ends at a full read")
  func newerEventAheadOfOlderCommit() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let a = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)
    let primed = try #require(runtime.cachedTabsSnapshot)
    var events = runtime.mobileEvents().makeAsyncIterator()

    let commit = try await runtime.commitNavigation(navigation(a, to: "https://a.example/next", at: 2))
    let carried = await tabsChange(at: commit.revision, in: &events) ?? nil
    let older = try #require(carried)
    let outOfBand = TabAction.open(
      request: OpenRequest(
        url: "https://sync.example/", title: nil, origin: .sync, isPrivate: false, after: nil, selecting: false, spaceId: nil, received: nil,
        pinnedKey: nil))
    let newer = try client.tabs.apply(action: outOfBand, nowMs: 3)
    let newerChange = await tabsChange(at: newer.revision, in: &events)
    #expect(newerChange == .some(nil))
    #expect(newer.revision == primed.revision + 2)

    runtime.receive(.tabsChanged(revision: newer.revision, change: nil))
    runtime.receive(.tabsChanged(revision: older.revision, change: older))
    #expect(runtime.cachedTabsSnapshot == nil)
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))

    runtime.receive(.tabsChanged(revision: newer.revision, change: nil))
    runtime.receive(.tabsChanged(revision: older.revision, change: older))
    #expect(runtime.cachedTabsSnapshot == client.tabs.snapshot())
    #expect(runtime.tabsSnapshot() == CoreMapping.snapshot(client.tabs.snapshot()))

    await runtime.close()
  }

  @Test("A change's event that arrives before the change is cached keeps the cached tabs", arguments: [false, true])
  func eventAheadOfItsOwnChange(trimmed: Bool) async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let a = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)

    let mark = runtime.tabsCacheMark
    let action = TabAction.close(id: a)
    let change = try client.tabs.apply(action: action, nowMs: 2)
    runtime.receive(.tabsChanged(revision: change.revision, change: nil))
    #expect(runtime.cachedTabsSnapshot == nil)
    if trimmed { runtime.trimMemory() }
    let patched = runtime.patchTabs(change, for: action, since: mark, client: client)
    #expect(patched == (trimmed ? nil : client.tabs.snapshot()))
    #expect(runtime.cachedTabsSnapshot == patched)

    await runtime.close()
  }

  @Test("An event that arrives during a full read keeps what was read, unless the cache was dropped or is newer")
  func eventDuringFullRead() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let client = try #require(runtime.client)
    let a = try #require(try runtime.apply(.open(url: "https://a.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1).selectedId)

    let mark = runtime.tabsCacheMark
    let older = client.tabs.snapshot()
    let change = try client.tabs.apply(action: .close(id: a), nowMs: 2)
    let fresh = client.tabs.snapshot()
    runtime.receive(.tabsChanged(revision: change.revision, change: nil))
    runtime.keepTabs(fresh, readSince: mark, client: client)
    #expect(runtime.cachedTabsSnapshot == fresh)
    runtime.keepTabs(older, readSince: mark, client: client)
    #expect(runtime.cachedTabsSnapshot == fresh)

    runtime.trimMemory()
    runtime.keepTabs(fresh, readSince: mark, client: client)
    #expect(runtime.cachedTabsSnapshot == nil)

    await runtime.close()
  }

  private func navigation(_ tabId: String, to url: String, at committedMs: Int64) -> CoreNavigationCommit {
    CoreNavigationCommit(
      tabId: tabId, navigationId: 1, url: url, title: "Next", faviconUrl: nil, transition: .link, canGoBack: true, canGoForward: false,
      committedMs: committedMs)
  }

  private func tabsChange(at revision: UInt64, in events: inout AsyncStream<MobileEvent>.Iterator) async -> TabsChange?? {
    while let event = await events.next(isolation: #isolation) {
      if case .tabsChanged(revision, let change) = event { return change }
    }
    return nil
  }
}

extension OmniboxInput {
  var isURL: Bool {
    if case .url = self { return true }
    return false
  }
}

@Suite("Event delivery", .timeLimit(.minutes(1)))
struct EventDeliveryTests {
  @Test("A change made right after opening is never lost", arguments: 0..<20)
  func changeRightAfterOpen(attempt: Int) async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    var events = runtime.events().makeAsyncIterator()
    let change = try runtime.apply(.open(url: "https://example.com/\(attempt)", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    var delivered = false
    while let event = await events.next() {
      if event == .tabsChanged(revision: change.revision) {
        delivered = true
        break
      }
    }
    #expect(delivered)
    await runtime.close()
  }
}
