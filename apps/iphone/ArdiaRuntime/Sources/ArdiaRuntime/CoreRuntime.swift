import ArdiaCoreKit
import ArdiaDesign
import ArdiaShell
import Foundation
import Synchronization
import UIKit
import WebKit
import os

nonisolated public enum CorePhase: Hashable, Sendable {
  case opening
  case open
  case failed(ArdiaShell.CoreError)
  case closed
}

nonisolated public struct CoreOpenReport: Hashable, Sendable {
  public var phase: CorePhase
  public var legacy: LegacyOutcome
  public var openDuration: Duration
}

public nonisolated final class CoreRuntime: CoreServices, CoreNavigationServices {
  struct State {
    var phase = CorePhase.opening
    var client: CoreClient?
    var waiters: [CheckedContinuation<CoreClient?, Never>] = []
    var listeners: [UUID: AsyncStream<ArdiaShell.CoreEvent>.Continuation] = [:]
    var mobileListeners: [UUID: AsyncStream<MobileEvent>.Continuation] = [:]
    var coalescer = EventCoalescer()
    var flushTask: Task<Void, Never>?
    var pump: Task<Void, Never>?
    var rules: (signature: String, rules: LiveContentRules)?
    var syncCycle: (@Sendable () async -> Void)?
    var remoteSuggestions = true
    var syncView: SyncView?
    var problem: ArdiaShell.StorageCode?
    var legacySettled = false
    var legacyShares: (system: URL, ledger: URL)?
    var cachedTabs: TabsSnapshot?
    var recentTabsChanges: [TabsChange] = []
    var cacheGeneration: UInt64 = 0
  }

  public typealias Opener = @Sendable (CoreConfig) async throws -> CoreClient

  static let signposter = OSSignposter(subsystem: AppIdentity.current.bundleRoot, category: "launch")
  private static let tabsChangeLimit = 32

  private let state = Mutex(State())
  private let flushDelay: Duration
  private let rulesCache: ContentRulesCache
  private let opener: Opener
  private let recover: Opener?
  private let unlocked: @Sendable () async -> Void
  private let forgetsStoredBrowsing: @Sendable () async -> Bool
  private let longestLaunchClear: Duration

  public init(
    flushDelay: Duration = .milliseconds(16), rulesCacheFile: URL? = nil, opener: @escaping Opener = { config in try await CoreClient.open(config) },
    recover: Opener? = CoreRuntime.setAsideDamagedAndReopen, unlocked: @escaping @Sendable () async -> Void = CoreRuntime.protectedDataAvailable,
    forgetsStoredBrowsing: @escaping @Sendable () async -> Bool = { await LiveServices.forgetStoredBrowsing() }, longestLaunchClear: Duration = .seconds(15)
  ) {
    self.flushDelay = flushDelay
    rulesCache = rulesCacheFile.map { ContentRulesCache(file: $0) } ?? .standard()
    self.opener = opener
    self.recover = recover
    self.unlocked = unlocked
    self.forgetsStoredBrowsing = forgetsStoredBrowsing
    self.longestLaunchClear = longestLaunchClear
  }

  public static func protectedDataAvailable() async {
    let notifications = NotificationCenter.default.notifications(named: UIApplication.protectedDataDidBecomeAvailableNotification)
    let waiting = notifications.makeAsyncIterator()
    guard await !MainActor.run(body: { UIApplication.shared.isProtectedDataAvailable }) else { return }
    _ = await waiting.next()
  }

  public var problem: ArdiaShell.StorageCode? { state.withLock { $0.problem } }

  public static let setAsideDamagedAndReopen: Opener? = { config in try await CoreClient.setAsideAndReopen(config) }

  public var phase: CorePhase { state.withLock { $0.phase } }
  public var isOpening: Bool { phase == .opening }
  public var client: CoreClient? { state.withLock { $0.client } }

  public func openedClient() async -> CoreClient? {
    enum Answer { case now(CoreClient?), wait }
    return await withCheckedContinuation { continuation in
      let answer = state.withLock { state -> Answer in
        switch state.phase {
        case .open: return .now(state.client)
        case .failed, .closed: return .now(nil)
        case .opening:
          state.waiters.append(continuation)
          return .wait
        }
      }
      if case .now(let client) = answer { continuation.resume(returning: client) }
    }
  }

  @concurrent
  public func open(paths: CorePaths, importsLegacy: Bool = true, fileManager: FileManager = .default) async -> CoreOpenReport {
    let signpost = Self.signposter.beginInterval("core.open")
    let clock = ContinuousClock()
    let started = clock.now
    do {
      try paths.prepare(fileManager: fileManager)
    } catch {
      Self.signposter.endInterval("core.open", signpost)
      return CoreOpenReport(phase: fail(.storage(code: .io)), legacy: .skipped, openDuration: clock.now - started)
    }
    let legacyDatabase = importsLegacy ? paths.legacyExpo.database() : nil
    let config = CoreConfig.standard(dataDirectory: paths.data, appGroupDirectory: paths.appGroupSystem, legacyExpoDatabase: legacyDatabase)
    let client: CoreClient
    do {
      client = try await openRecovering(config)
    } catch {
      Self.signposter.endInterval("core.open", signpost)
      return CoreOpenReport(phase: fail(error), legacy: .skipped, openDuration: clock.now - started)
    }
    state.withLock { $0.problem = nil }
    let openDuration = clock.now - started
    Self.signposter.endInterval("core.open", signpost)
    var legacy = LegacyOutcome.skipped
    if importsLegacy {
      legacy = await LegacyExpoImport.run(client, paths: paths)
    }
    if legacy == .failed || legacy == .newer {
      let code: ArdiaShell.StorageCode = legacy == .newer ? .newerSchema : .io
      report(code)
    } else {
      state.withLock { $0.legacySettled = true }
    }
    await clearLeftFromLastSession(client)
    configureOmnibox(client, customEngines: [])
    guard install(client) else {
      try? await client.close()
      return CoreOpenReport(phase: .closed, legacy: legacy, openDuration: openDuration)
    }
    _ = try? await ingestOutboxReport()
    try? await client.core.prune()
    _ = currentTabsSnapshot(client)
    return CoreOpenReport(phase: .open, legacy: legacy, openDuration: openDuration)
  }

  private func clearLeftFromLastSession(_ client: CoreClient) async {
    guard let attempt = client.clearOnExit.beginLaunch() else { return }
    let sessionGone = (try? await client.clearOnExit.forgetSession(attempt: attempt)) == true
    let restGone = await Self.answer(within: longestLaunchClear, of: forgetsStoredBrowsing)
    _ = try? client.clearOnExit.finish(attempt: attempt, everythingGone: sessionGone && restGone)
  }

  static func answer(within limit: Duration, of work: @escaping @Sendable () async -> Bool) async -> Bool {
    let (answers, continuation) = AsyncStream.makeStream(of: Bool.self)
    let working = Task { continuation.yield(await work()) }
    let waiting = Task {
      try? await Task.sleep(for: limit)
      continuation.yield(false)
    }
    defer {
      working.cancel()
      waiting.cancel()
    }
    for await answer in answers { return answer }
    return false
  }

  func forgetSession(_ attempt: ExitClearAttempt) async -> Bool {
    guard let client else { return false }
    let gone = (try? await client.clearOnExit.forgetSession(attempt: attempt)) == true
    state.withLock { state in
      guard state.client === client else { return }
      state.cacheGeneration &+= 1
      state.cachedTabs = nil
    }
    return gone
  }

  private func openRecovering(_ config: CoreConfig) async throws(ArdiaShell.CoreError) -> CoreClient {
    var recovered = false
    while true {
      do {
        return try await opener(config)
      } catch {
        let mapped = CoreMapping.error(folding: error)
        switch mapped {
        case .storage(.protectedDataUnavailable):
          report(.protectedDataUnavailable)
          await unlocked()
          guard !Task.isCancelled else { throw mapped }
        case .storage(.corrupt) where !recovered && recover != nil:
          recovered = true
          guard let recover else { throw mapped }
          do {
            return try await recover(config)
          } catch {
            throw CoreMapping.error(folding: error)
          }
        default:
          throw mapped
        }
      }
    }
  }

  private func report(_ code: ArdiaShell.StorageCode) {
    state.withLock { $0.problem = code }
    broadcast([.storageProblem(code: code)])
  }

  public var legacyImportSettled: Bool { state.withLock { $0.legacySettled } }

  public func setLegacyShares(system: URL?, ledger: URL) {
    state.withLock { $0.legacyShares = system.map { ($0, ledger) } }
  }

  private func fail(_ error: ArdiaShell.CoreError) -> CorePhase {
    let phase = CorePhase.failed(error)
    let waiters = state.withLock { state in
      state.phase = phase
      defer { state.waiters.removeAll() }
      return state.waiters
    }
    for waiter in waiters { waiter.resume(returning: nil) }
    if case .storage(let code) = error {
      report(code)
    } else {
      report(.io)
    }
    return phase
  }

  private func install(_ client: CoreClient) -> Bool {
    let subscription = client.events()
    let pump = Task(priority: .utility) { [weak self] in
      for await event in subscription {
        guard !Task.isCancelled, let self else { return }
        self.receive(event)
      }
    }
    let installed = state.withLock { state -> (waiters: [CheckedContinuation<CoreClient?, Never>], listeners: [AsyncStream<ArdiaShell.CoreEvent>.Continuation])? in
      guard state.phase != .closed else { return nil }
      state.client = client
      state.phase = .open
      state.pump = pump
      defer { state.waiters.removeAll() }
      return (state.waiters, Array(state.listeners.values))
    }
    guard let installed else {
      pump.cancel()
      return false
    }
    for waiter in installed.waiters { waiter.resume(returning: client) }
    for listener in installed.listeners { listener.yield(.resync) }
    return true
  }

  func receive(_ event: MobileEvent) {
    if case .tabsChanged(let revision, let change) = event { syncTabs(to: revision, change: change) }
    let mobileListeners = state.withLock { Array($0.mobileListeners.values) }
    for listener in mobileListeners { listener.yield(event) }
    guard let shellEvent = CoreMapping.event(event) else { return }
    state.withLock { state in
      guard state.phase != .closed else { return }
      state.coalescer.add(shellEvent)
      guard state.flushTask == nil else { return }
      state.flushTask = Task(priority: .userInitiated) { [weak self, flushDelay] in
        try? await Task.sleep(for: flushDelay)
        guard !Task.isCancelled else { return }
        self?.flush()
      }
    }
  }

  var pendingFlush: Task<Void, Never>? { state.withLock { $0.flushTask } }

  private func flush() {
    state.withLock { state in
      guard state.phase != .closed else { return }
      state.flushTask = nil
      for event in state.coalescer.drain() {
        for listener in state.listeners.values { listener.yield(event) }
      }
    }
  }

  private func broadcast(_ events: [ArdiaShell.CoreEvent]) {
    let listeners = state.withLock { Array($0.listeners.values) }
    for event in events {
      for listener in listeners { listener.yield(event) }
    }
  }

  public func events() -> AsyncStream<ArdiaShell.CoreEvent> {
    let (stream, continuation) = AsyncStream.makeStream(of: ArdiaShell.CoreEvent.self, bufferingPolicy: .bufferingNewest(64))
    let key = UUID()
    let phase = state.withLock { state -> CorePhase in
      if state.phase != .closed { state.listeners[key] = continuation }
      return state.phase
    }
    guard phase != .closed else {
      continuation.finish()
      return stream
    }
    continuation.onTermination = { [weak self] _ in
      self?.state.withLock { _ = $0.listeners.removeValue(forKey: key) }
    }
    if phase == .open { continuation.yield(.resync) }
    if let problem = state.withLock({ $0.problem }) { continuation.yield(.storageProblem(code: problem)) }
    return stream
  }

  func mobileEvents() -> AsyncStream<MobileEvent> {
    let (stream, continuation) = AsyncStream.makeStream(of: MobileEvent.self, bufferingPolicy: .bufferingNewest(64))
    let key = UUID()
    let closed = state.withLock { state -> Bool in
      if state.phase != .closed { state.mobileListeners[key] = continuation }
      return state.phase == .closed
    }
    if closed {
      continuation.finish()
    } else {
      continuation.onTermination = { [weak self] _ in
        self?.state.withLock { _ = $0.mobileListeners.removeValue(forKey: key) }
      }
    }
    return stream
  }

  public func setSyncCycle(_ cycle: (@Sendable () async -> Void)?) {
    state.withLock { $0.syncCycle = cycle }
  }

  func setRemoteSuggestions(_ enabled: Bool) {
    state.withLock { $0.remoteSuggestions = enabled }
  }

  var remoteSuggestionsEnabled: Bool { state.withLock { $0.remoteSuggestions } }

  public var syncView: SyncView? { state.withLock { $0.syncView } }

  func setSyncView(_ view: SyncView?) {
    state.withLock { $0.syncView = view }
    if let client, let search = view?.search {
      configureOmnibox(client, customEngines: search.customEngines)
    }
  }

  func configureOmnibox(_ client: CoreClient, customEngines: [CustomEngine]) {
    var engine = "google"
    if case .text(let id) = client.settings.get(key: .searchEngine) { engine = id }
    if case .bool(let on) = client.settings.get(key: .searchSuggestions) { setRemoteSuggestions(on) }
    let config = SearchConfig(engineId: engine, customEngines: customEngines, websiteFirst: false, switchToOpenTab: true)
    if (try? client.omnibox.configure(config: config)) == nil {
      try? client.omnibox.configure(config: SearchConfig(engineId: "google", customEngines: customEngines, websiteFirst: false, switchToOpenTab: true))
    }
  }

  public func validateExternalUrl(_ text: String, source: ArdiaShell.UrlSource) throws(ArdiaShell.CoreError) -> ArdiaShell.ValidatedUrl {
    do {
      return CoreMapping.validated(try mobileValidate(text, CoreMapping.source(source)))
    } catch {
      throw CoreMapping.error(folding: error)
    }
  }

  public func displayUrl(_ url: String) -> ArdiaShell.DisplayUrl {
    CoreMapping.display(mobileDisplay(url))
  }

  public var tabsRevision: UInt64 {
    client?.tabs.revision() ?? 0
  }

  struct TabsCacheMark: Sendable {
    let snapshot: TabsSnapshot?
    let generation: UInt64
  }

  var cachedTabsSnapshot: TabsSnapshot? { tabsCacheMark.snapshot }

  var tabsCacheMark: TabsCacheMark {
    state.withLock { TabsCacheMark(snapshot: $0.cachedTabs, generation: $0.cacheGeneration) }
  }

  public func tabsSnapshot() -> CoreTabsSnapshot {
    guard let client else { return .empty }
    return CoreMapping.snapshot(currentTabsSnapshot(client))
  }

  private func syncTabs(to revision: UInt64, change: TabsChange?) {
    state.withLock { state in
      if let change, state.phase != .closed {
        state.recentTabsChanges.append(change)
        if state.recentTabsChanges.count > Self.tabsChangeLimit { state.recentTabsChanges.removeFirst() }
      }
      guard let cached = state.cachedTabs, cached.revision < revision else { return }
      state.cachedTabs = change.flatMap { Self.applyDelta($0, to: cached) }
    }
  }

  func tabsChanges(after revision: UInt64, through target: UInt64) -> [TabsChange]? {
    guard target > revision, target - revision <= Self.tabsChangeLimit else { return nil }
    return state.withLock { state in
      var changes: [TabsChange] = []
      for next in (revision + 1)...target {
        guard let change = state.recentTabsChanges.last(where: { $0.revision == next }) else { return nil }
        changes.append(change)
      }
      return changes
    }
  }

  func currentTabsSnapshot(_ client: CoreClient) -> TabsSnapshot {
    let revision = client.tabs.revision()
    let mark = tabsCacheMark
    if let cached = mark.snapshot, cached.revision == revision {
      return cached
    }
    let fresh = client.tabs.snapshot()
    keepTabs(fresh, readSince: mark, client: client)
    return fresh
  }

  func keepTabs(_ fresh: TabsSnapshot, readSince mark: TabsCacheMark, client: CoreClient) {
    state.withLock { state in
      guard state.client === client, state.cacheGeneration == mark.generation else { return }
      if let cached = state.cachedTabs, cached.revision > fresh.revision { return }
      state.cachedTabs = fresh
    }
  }

  @discardableResult
  public func apply(_ action: CoreTabAction, nowMs: Int64) throws(ArdiaShell.CoreError) -> CoreTabsSnapshot {
    let mobile: TabAction =
      switch action {
      case .open(let url, let isPrivate, let fromAnotherApp):
        .open(
          request: OpenRequest(
            url: url, title: nil, origin: fromAnotherApp ? .link : .typed, isPrivate: isPrivate, after: nil, selecting: true,
            spaceId: nil, received: nil, pinnedKey: nil))
      case .select(let id): .select(id: id)
      case .close(let id): .close(id: id)
      case .closeAll: .closeAll
      }
    guard let client else { throw .storage(code: .busy) }
    let (_, patched) = try applyMobileWithSnapshot(mobile, client: client, nowMs: nowMs)
    return CoreMapping.snapshot(patched ?? currentTabsSnapshot(client))
  }

  @discardableResult
  func applyMobile(_ action: TabAction, nowMs: Int64 = Date().unixMilliseconds) throws(ArdiaShell.CoreError) -> TabsChange {
    guard let client else { throw .storage(code: .busy) }
    return try applyMobileWithSnapshot(action, client: client, nowMs: nowMs).change
  }

  @discardableResult
  func changeTabs(_ change: (CoreClient) throws -> TabsChange) throws(ArdiaShell.CoreError) -> TabsChange {
    guard let client else { throw .storage(code: .busy) }
    let result: TabsChange
    do {
      result = try change(client)
    } catch {
      throw CoreMapping.error(folding: error)
    }
    state.withLock { state in
      guard state.client === client else { return }
      state.cacheGeneration &+= 1
      state.cachedTabs = nil
    }
    return result
  }

  private func applyMobileWithSnapshot(
    _ action: TabAction, client: CoreClient, nowMs: Int64
  ) throws(ArdiaShell.CoreError) -> (change: TabsChange, snapshot: TabsSnapshot?) {
    let mark = tabsCacheMark
    let change: TabsChange
    do {
      change = try client.tabs.apply(action: action, nowMs: nowMs)
    } catch {
      throw CoreMapping.error(folding: error)
    }
    return (change, patchTabs(change, for: action, since: mark, client: client))
  }

  func patchTabs(_ change: TabsChange, for action: TabAction, since mark: TabsCacheMark, client: CoreClient) -> TabsSnapshot? {
    state.withLock { state in
      guard state.client === client else { return nil }
      let cached = state.cachedTabs ?? (state.cacheGeneration == mark.generation ? mark.snapshot : nil)
      let next = cached.flatMap { Self.applyDelta(change, for: action, to: $0) }
      state.cacheGeneration &+= 1
      state.cachedTabs = next
      return next
    }
  }

  static func applyDelta(_ change: TabsChange, for action: TabAction, to cached: TabsSnapshot) -> TabsSnapshot? {
    guard deltaCoversAction(action, change: change, cached: cached) else { return nil }
    return applyDelta(change, to: cached)
  }

  static func applyDelta(_ change: TabsChange, to cached: TabsSnapshot) -> TabsSnapshot? {
    let changeMutated =
      !change.upserted.isEmpty || !change.removedIds.isEmpty || !change.endedPageIds.isEmpty || change.clearArchived || change.opened != nil
      || change.spaces != nil
    let expectedRevision = changeMutated ? (cached.revision == .max ? .max : cached.revision + 1) : cached.revision
    guard change.revision == expectedRevision else { return nil }
    var open = cached.open
    var privates = cached.privates
    if !change.removedIds.isEmpty || !change.endedPageIds.isEmpty {
      let removed = Set(change.removedIds).union(change.endedPageIds)
      open.removeAll { removed.contains($0.id) }
      privates.removeAll { removed.contains($0.id) }
    }
    for tab in change.upserted {
      if tab.archivedAtMs != nil {
        open.removeAll { $0.id == tab.id }
      } else {
        upsert(tab, into: &open)
      }
    }
    return TabsSnapshot(
      revision: change.revision,
      open: open,
      privates: privates,
      selectedId: change.selectedId,
      archivedCount: change.archivedCount,
      canReopen: change.canReopen,
      spaces: change.spaces ?? cached.spaces
    )
  }

  private static func deltaCoversAction(_ action: TabAction, change: TabsChange, cached: TabsSnapshot) -> Bool {
    let privateIds = Set(cached.privates.map(\.id))
    let selectedWasPrivate = cached.selectedId.map(privateIds.contains) ?? false
    switch action {
    case .open(let request):
      if request.isPrivate || change.opened?.isPrivate == true { return false }
      if request.selecting && selectedWasPrivate { return false }
      return true
    case .select(let id):
      if selectedWasPrivate { return false }
      if let id, privateIds.contains(id) { return false }
      return true
    case .update(let id, _), .move(let id, _):
      return !privateIds.contains(id)
    case .reopenLastClosed, .restoreArchived:
      return !selectedWasPrivate
    case .close(let id):
      return !privateIds.contains(id)
    case .closePrivate, .closeAllPrivate:
      return false
    case .closeAll, .forgetAll:
      return privateIds.isEmpty
    case .archive, .deleteArchived, .clearArchive, .moveToSpace, .moveTabsToSpace, .runAutoArchive:
      return true
    }
  }

  private static func upsert(_ tab: MobileTab, into list: inout [MobileTab]) {
    if let existing = list.firstIndex(where: { $0.id == tab.id }) {
      if list[existing].position == tab.position {
        list[existing] = tab
        return
      }
      list.remove(at: existing)
    }
    let index = list.firstIndex { $0.position > tab.position } ?? list.endIndex
    list.insert(tab, at: index)
  }

  public func ingestOutbox() async throws(ArdiaShell.CoreError) -> UInt32 {
    try await ingestOutboxReport().applied
  }

  public func ingestOutboxReport() async throws(ArdiaShell.CoreError) -> ArdiaShell.OutboxReport {
    guard let client = await openedClient() else { throw .closed }
    if let shares = state.withLock({ $0.legacySettled ? $0.legacyShares : nil }) {
      LegacyShareInbox.handOff(system: shares.system, ledgerFile: shares.ledger)
    }
    do {
      return CoreMapping.report(try await client.ingestOutbox())
    } catch {
      throw CoreMapping.error(error)
    }
  }

  public func runSyncCycle() async {
    let cycle = state.withLock { $0.syncCycle }
    await cycle?()
  }

  public func checkpoint() async throws(ArdiaShell.CoreError) {
    guard let client else { return }
    do {
      try await client.checkpoint()
    } catch {
      throw CoreMapping.error(error)
    }
  }

  public func trimMemory() {
    state.withLock { state in
      state.cachedTabs = nil
      state.cacheGeneration &+= 1
    }
    client?.core.trimMemory()
  }

  public func close() async {
    let (client, pump, listeners, mobileListeners, waiters) = state.withLock { state in
      state.phase = .closed
      state.flushTask?.cancel()
      state.flushTask = nil
      state.coalescer = EventCoalescer()
      defer {
        state.client = nil
        state.pump = nil
        state.listeners.removeAll()
        state.mobileListeners.removeAll()
        state.waiters.removeAll()
        state.rules = nil
        state.cachedTabs = nil
        state.recentTabsChanges.removeAll()
        state.cacheGeneration &+= 1
      }
      return (state.client, state.pump, Array(state.listeners.values), Array(state.mobileListeners.values), state.waiters)
    }
    pump?.cancel()
    for waiter in waiters { waiter.resume(returning: nil) }
    for listener in listeners { listener.finish() }
    for listener in mobileListeners { listener.finish() }
    try? await client?.close()
  }

  public var omnibox: (any OmniboxServices)? { LiveOmnibox(runtime: self) }

  public func commitNavigation(_ commit: CoreNavigationCommit) async throws(ArdiaShell.CoreError) -> CoreNavigationOutcome {
    guard let client = await openedClient() else { throw .closed }
    let mobile = NavigationCommit(
      tabId: commit.tabId,
      navigationId: commit.navigationId,
      url: commit.url,
      title: commit.title,
      faviconUrl: commit.faviconUrl,
      transition: CoreMapping.transition(commit.transition),
      canGoBack: commit.canGoBack,
      canGoForward: commit.canGoForward,
      committedMs: commit.committedMs
    )
    do {
      let outcome = try await client.tabs.commitNavigation(commit: mobile)
      return CoreNavigationOutcome(revision: outcome.revision, tabChanged: outcome.tabChanged)
    } catch {
      throw CoreMapping.error(folding: error)
    }
  }

  @concurrent
  public func contentRules(bundledDir: String?, lists: [CoreFilterList]) async throws(ArdiaShell.CoreError) -> (any CoreContentRules)? {
    guard !lists.isEmpty else { return nil }
    guard let client = await openedClient() else { throw .closed }
    let signature = ContentRulesCache.signature(bundledDir: bundledDir, lists: lists, coreVersion: mobileCoreVersion())
    if let cached = state.withLock({ $0.rules }), cached.signature == signature { return cached.rules }
    let prefix = mobileRulesPrefix()
    if let manifest = rulesCache.load(signature: signature), await Self.storeHasAll(manifest.chunks) {
      let rules = LiveContentRules(prefix: prefix, chunks: manifest.coreChunks, rules: nil)
      state.withLock { $0.rules = (signature, rules) }
      return rules
    }
    let inputs = lists.map { list in
      FilterListInput(
        id: list.id,
        source: {
          switch list.source {
          case .bundled: FilterListSource.bundled
          case .filters(let text): FilterListSource.filters(text: text)
          }
        }())
    }
    let built: ContentRules
    do {
      built = try await client.core.contentRules(bundledDir: bundledDir, lists: inputs)
    } catch {
      throw CoreMapping.error(folding: error)
    }
    let chunks = built.chunks()
    rulesCache.save(
      ContentRulesManifest(
        signature: signature,
        chunks: chunks.map { .init(listId: $0.listId, identifier: $0.identifier, version: $0.version, ruleCount: $0.ruleCount) }))
    let rules = LiveContentRules(
      prefix: prefix,
      chunks: chunks.map { CoreContentRuleChunk(listId: $0.listId, identifier: $0.identifier, version: $0.version, ruleCount: $0.ruleCount) },
      rules: built
    )
    state.withLock { $0.rules = (signature, rules) }
    return rules
  }

  @MainActor
  private static func storeHasAll(_ chunks: [ContentRulesManifest.Chunk]) async -> Bool {
    guard let store = WKContentRuleListStore.default(), let available = await store.availableIdentifiers() else { return false }
    let stored = Set(available)
    return chunks.allSatisfy { stored.contains($0.identifier + "-" + $0.version) }
  }
}
