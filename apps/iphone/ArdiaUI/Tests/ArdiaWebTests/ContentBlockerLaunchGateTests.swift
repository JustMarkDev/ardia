#if canImport(WebKit)
import Foundation
import Synchronization
import Testing
import WebKit
@testable import ArdiaWeb

private final class GatedRuleSource: ContentRuleSource {
  let specs: [ContentRuleListSpec]
  private var released = false
  private var waiters: [CheckedContinuation<Void, Never>] = []
  private(set) var ruleListCalls = 0
  var exemptHosts: Set<String> = []

  init(specs: [ContentRuleListSpec] = []) {
    self.specs = specs
  }

  func release() {
    released = true
    let pending = waiters
    waiters.removeAll()
    for waiter in pending { waiter.resume() }
  }

  func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec] {
    ruleListCalls += 1
    if !released {
      await withCheckedContinuation { continuation in
        if released {
          continuation.resume()
        } else {
          waiters.append(continuation)
        }
      }
    }
    return specs
  }

  func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool {
    guard let host else { return true }
    return !exemptHosts.contains(host)
  }
}

private final class SequencedRuleSource: ContentRuleSource {
  private var replies: [[ContentRuleListSpec]]
  private var gates: [CheckedContinuation<Void, Never>?]
  private var released: [Bool]
  private var nextIndex = 0
  private var arrivalWaiters: [Int: CheckedContinuation<Void, Never>] = [:]

  init(replies: [[ContentRuleListSpec]]) {
    self.replies = replies
    self.gates = Array(repeating: nil, count: replies.count)
    self.released = Array(repeating: false, count: replies.count)
  }

  func waitForCall(_ index: Int) async {
    if nextIndex > index { return }
    await withCheckedContinuation { continuation in
      if nextIndex > index {
        continuation.resume()
      } else {
        arrivalWaiters[index] = continuation
      }
    }
  }

  func release(_ index: Int) {
    released[index] = true
    if let gate = gates[index] {
      gates[index] = nil
      gate.resume()
    }
  }

  func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec] {
    let index = nextIndex
    nextIndex += 1
    arrivalWaiters.removeValue(forKey: index)?.resume()
    if !released[index] {
      await withCheckedContinuation { continuation in
        if released[index] {
          continuation.resume()
        } else {
          gates[index] = continuation
        }
      }
    }
    return replies[index]
  }

  func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool {
    true
  }
}

@Suite(.serialized) struct ContentBlockerReadinessTests {
  @Test func noContentRulesIsImmediatelyReady() async {
    let blocker = ContentBlocker()
    #expect(blocker.isReady)
    let start = ContinuousClock.now
    await blocker.waitUntilReady(timeout: .seconds(5))
    #expect(ContinuousClock.now - start < .milliseconds(100))
  }

  @Test func assigningRuleSourceWaitsUntilFirstRefreshCompletes() async {
    let source = GatedRuleSource()
    let blocker = ContentBlocker()
    #expect(blocker.isReady)

    blocker.source = source
    #expect(!blocker.isReady)

    let waited = Mutex(false)
    let waiter = Task {
      await blocker.waitUntilReady(timeout: .seconds(5))
      waited.withLock { $0 = true }
    }

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    try? await Task.sleep(for: .milliseconds(30))
    #expect(!blocker.isReady)
    #expect(!waited.withLock { $0 })

    source.release()
    await refreshTask.value
    await waiter.value
    #expect(blocker.isReady)
    #expect(waited.withLock { $0 })
  }

  @Test func waitUntilReadyRespectsTimeoutCapWhenRefreshStalls() async {
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .milliseconds(50))
    #expect(!blocker.isReady)

    let start = ContinuousClock.now
    await blocker.waitUntilReady()
    let elapsed = ContinuousClock.now - start
    #expect(elapsed >= .milliseconds(35))
    #expect(elapsed < .seconds(2))
    #expect(!blocker.isReady)
  }

  @Test func cancellingWaiterReturnsPromptlyWithoutBlocking() async {
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(30))

    let waiter = Task {
      await blocker.waitUntilReady()
    }
    try? await Task.sleep(for: .milliseconds(20))
    let start = ContinuousClock.now
    waiter.cancel()
    await waiter.value
    #expect(ContinuousClock.now - start < .seconds(2))
    #expect(!blocker.isReady)
  }

  @Test func invalidRuleJSONStillMarksBlockerReady() async throws {
    let invalid = try #require(ContentRuleListSpec(identifier: "invalid-\(UUID().uuidString)", version: "1", json: "not-json"))
    let source = GatedRuleSource(specs: [invalid])
    source.release()
    let blocker = ContentBlocker(source: source)
    #expect(!blocker.isReady)

    await blocker.refresh(isPrivate: false)
    #expect(blocker.isReady)
  }

  @Test func overlappingRefreshDoesNotPrematurelyUnblockOrOverwriteNewerRules() async throws {
    let oldJSON = #"[{"trigger":{"url-filter":".*/old\\.js"},"action":{"type":"block"}}]"#
    let newJSON = #"[{"trigger":{"url-filter":".*/new\\.js"},"action":{"type":"block"}}]"#
    let oldSpec = try #require(ContentRuleListSpec(identifier: "race-old-\(UUID().uuidString)", version: "1", json: oldJSON))
    let newSpec = try #require(ContentRuleListSpec(identifier: "race-new-\(UUID().uuidString)", version: "1", json: newJSON))
    defer {
      Task {
        try? await WKContentRuleListStore.default()?.removeContentRuleList(forIdentifier: oldSpec.storeIdentifier)
        try? await WKContentRuleListStore.default()?.removeContentRuleList(forIdentifier: newSpec.storeIdentifier)
      }
    }

    let source = SequencedRuleSource(replies: [[oldSpec], [newSpec]])
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))
    let controller = WKUserContentController()
    blocker.prepare(controller, forHost: "example.test", isPrivate: false)

    let waiterDone = Mutex(false)
    let waiter = Task {
      await blocker.waitUntilReady(timeout: .seconds(5))
      waiterDone.withLock { $0 = true }
    }

    let firstRefresh = Task { await blocker.refresh(isPrivate: false) }
    await source.waitForCall(0)

    let secondRefresh = Task { await blocker.refresh(isPrivate: false) }
    await source.waitForCall(1)

    source.release(0)
    await firstRefresh.value
    try? await Task.sleep(for: .milliseconds(30))
    #expect(!blocker.isReady)
    #expect(!waiterDone.withLock { $0 })
    #expect(blocker.installedRuleIdentifiers(on: controller).isEmpty)

    source.release(1)
    await secondRefresh.value
    await waiter.value
    #expect(blocker.isReady)
    #expect(waiterDone.withLock { $0 })
    #expect(blocker.installedRuleIdentifiers(on: controller) == [newSpec.storeIdentifier])

    let slowOverwriterSource = SequencedRuleSource(replies: [[oldSpec], [newSpec]])
    blocker.source = slowOverwriterSource
    #expect(!blocker.isReady)

    let slowFirst = Task { await blocker.refresh(isPrivate: false) }
    await slowOverwriterSource.waitForCall(0)
    let fastSecond = Task { await blocker.refresh(isPrivate: false) }
    await slowOverwriterSource.waitForCall(1)

    slowOverwriterSource.release(1)
    await fastSecond.value
    #expect(blocker.isReady)
    #expect(blocker.installedRuleIdentifiers(on: controller) == [newSpec.storeIdentifier])

    slowOverwriterSource.release(0)
    await slowFirst.value
    #expect(blocker.installedRuleIdentifiers(on: controller) == [newSpec.storeIdentifier])
  }

  @Test func cancelledRefreshDoesNotMarkBlockerReady() async {
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    try? await Task.sleep(for: .milliseconds(20))
    refreshTask.cancel()
    source.release()
    await refreshTask.value
    #expect(!blocker.isReady)
  }
}

#if canImport(UIKit)
import ArdiaShell
import UIKit

@Suite(.serialized) struct WebTabBlockerLaunchGateTests {
  private static func adBlockRuleSpec(identifier: String) throws -> ContentRuleListSpec {
    let json = #"[{"trigger":{"url-filter":".*/ads/cbr\\.js"},"action":{"type":"block"}}]"#
    return try #require(ContentRuleListSpec(identifier: identifier, version: "1", json: json))
  }

  private static func waitUntil(timeout: Duration = .seconds(5), condition: () -> Bool) async -> Bool {
    let deadline = ContinuousClock.now + timeout
    while ContinuousClock.now < deadline {
      if condition() { return true }
      try? await Task.sleep(for: .milliseconds(15))
    }
    return condition()
  }

  @Test func pendingURLWaitsForBlockerAndInstallsRuleListBeforeFirstLoad() async throws {
    let url = try #require(URL(string: "https://example.test/page"))
    let spec = try Self.adBlockRuleSpec(identifier: "gate-url-\(UUID().uuidString)")
    defer {
      Task { try? await WKContentRuleListStore.default()?.removeContentRuleList(forIdentifier: spec.storeIdentifier) }
    }

    let source = GatedRuleSource(specs: [spec])
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: nil),
      blocker: blocker
    )
    let tab = session.tab(for: CoreTab(id: "gate-url", url: url.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    defer { tab.discard() }

    tab.makeLive()
    let view = try #require(tab.webView)
    try? await Task.sleep(for: .milliseconds(60))
    #expect(view.url == nil)
    #expect(!view.isLoading)
    #expect(blocker.installedRuleIdentifiers(on: view.configuration.userContentController).isEmpty)

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    source.release()
    await refreshTask.value

    let started = await Self.waitUntil { view.url == url || view.isLoading }
    #expect(started)
    #expect(blocker.installedRuleIdentifiers(on: view.configuration.userContentController) == [spec.storeIdentifier])
  }

  @Test func restoredTabWaitsForBlockerAndInstallsRuleListBeforeLoading() async throws {
    let url = try #require(URL(string: "https://restored.test/article"))
    let directory = FileManager.default.temporaryDirectory.appending(path: "gate-restore-\(UUID().uuidString)", directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }

    let sessions = SessionStateStore(directory: directory)
    sessions.save(Data([0x01, 0x02, 0x03]), for: "restored-1")
    await sessions.flushed()

    let spec = try Self.adBlockRuleSpec(identifier: "gate-restore-\(UUID().uuidString)")
    defer {
      Task { try? await WKContentRuleListStore.default()?.removeContentRuleList(forIdentifier: spec.storeIdentifier) }
    }
    let source = GatedRuleSource(specs: [spec])
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))
    let restoreSession = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: directory),
      blocker: blocker
    )
    let restoredTab = restoreSession.tab(for: CoreTab(id: "restored-1", url: url.absoluteString, title: "", isPrivate: false, lastActiveMs: 1))
    defer { restoredTab.discard() }

    restoredTab.makeLive()
    let view = try #require(restoredTab.webView)
    try? await Task.sleep(for: .milliseconds(100))
    #expect(view.url == nil)
    #expect(!view.isLoading)
    #expect(blocker.installedRuleIdentifiers(on: view.configuration.userContentController).isEmpty)

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    source.release()
    await refreshTask.value

    let started = await Self.waitUntil { view.url == url || view.isLoading }
    #expect(started)
    #expect(blocker.installedRuleIdentifiers(on: view.configuration.userContentController) == [spec.storeIdentifier])
  }

  @Test func tabClosedOrUnloadedBeforeReadyStartsNoLoad() async throws {
    let closedURL = try #require(URL(string: "https://closed.test/"))
    let unloadedURL = try #require(URL(string: "https://unloaded.test/"))
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: nil),
      blocker: blocker
    )

    let closedTab = session.tab(for: CoreTab(id: "closed-before-ready", url: closedURL.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    let unloadedTab = session.tab(for: CoreTab(id: "unloaded-before-ready", url: unloadedURL.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    defer { unloadedTab.discard() }

    closedTab.makeLive()
    unloadedTab.makeLive()
    let closedView = try #require(closedTab.webView)
    let unloadedView = try #require(unloadedTab.webView)
    try? await Task.sleep(for: .milliseconds(40))
    closedTab.discard()
    unloadedTab.unload()

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    source.release()
    await refreshTask.value
    try? await Task.sleep(for: .milliseconds(60))
    #expect(closedView.url == nil)
    #expect(!closedView.isLoading)
    #expect(unloadedView.url == nil)
    #expect(!unloadedView.isLoading)

    unloadedTab.makeLive()
    let resumedView = try #require(unloadedTab.webView)
    #expect(resumedView.url == unloadedURL || resumedView.isLoading)
  }

  @Test func tabProceedsAfterReadyTimeoutCapWhenRefreshStalls() async throws {
    let url = try #require(URL(string: "https://capped.test/"))
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .milliseconds(60))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: nil),
      blocker: blocker
    )
    let tab = session.tab(for: CoreTab(id: "timeout-tab", url: url.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    defer { tab.discard() }

    tab.makeLive()
    let view = try #require(tab.webView)
    #expect(view.url == nil)
    #expect(!view.isLoading)

    let started = await Self.waitUntil(timeout: .seconds(2)) { view.url == url || view.isLoading }
    #expect(started)
  }

  @Test func newerLoadWhileWaitingSupersedesHeldInitialLoad() async throws {
    let first = try #require(URL(string: "https://first.test/"))
    let second = try #require(URL(string: "https://second.test/"))
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: nil),
      blocker: blocker
    )
    let tab = session.tab(for: CoreTab(id: "supersede", url: first.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    defer { tab.discard() }

    tab.makeLive()
    let view = try #require(tab.webView)
    try? await Task.sleep(for: .milliseconds(30))
    tab.load(second)
    try? await Task.sleep(for: .milliseconds(30))
    #expect(view.url == nil)
    #expect(!view.isLoading)

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    source.release()
    await refreshTask.value

    let startedSecond = await Self.waitUntil { view.url == second }
    #expect(startedSecond)
    #expect(view.url == second)
  }

  @Test func readyBlockerLoadsSynchronouslyWithoutWaiting() async throws {
    let url = try #require(URL(string: "https://sync.test/"))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: nil)
    )
    #expect(session.blocker.isReady)
    let tab = session.tab(for: CoreTab(id: "sync-tab", url: url.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    defer { tab.discard() }

    tab.makeLive()
    let view = try #require(tab.webView)
    #expect(view.url == url || view.isLoading)
  }

  @Test func stopLoadingWhileWaitingPreventsReplayAfterParkAndMakeLive() async throws {
    let url = try #require(URL(string: "https://stopped.test/"))
    let source = GatedRuleSource()
    let blocker = ContentBlocker(source: source, readyTimeout: .seconds(5))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil),
      downloads: DownloadCenter(directory: nil),
      sessions: SessionStateStore(directory: nil),
      blocker: blocker
    )
    let tab = session.tab(for: CoreTab(id: "stop-while-waiting", url: url.absoluteString, title: "", isPrivate: true, lastActiveMs: 1))
    defer { tab.discard() }

    tab.makeLive()
    let view = try #require(tab.webView)
    try? await Task.sleep(for: .milliseconds(30))
    tab.stopLoading()

    let refreshTask = Task { await blocker.refresh(isPrivate: false) }
    source.release()
    await refreshTask.value

    tab.park()
    tab.makeLive()
    try? await Task.sleep(for: .milliseconds(40))
    #expect(view.url == nil)
    #expect(!view.isLoading)
  }
}
#endif
#endif
