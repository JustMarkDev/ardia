import Foundation
import Synchronization

public nonisolated final class PreviewCoreServices: CoreServices {
  private struct State {
    var snapshot: CoreTabsSnapshot
    var continuations: [UUID: AsyncStream<CoreEvent>.Continuation] = [:]
    var checkpoints = 0
    var trims = 0
    var isClosed = false
  }

  private let state: Mutex<State>
  private let makeID: @Sendable () -> String

  public init(tabs: [CoreTab] = [], selectedId: String? = nil, makeID: @escaping @Sendable () -> String = { UUID().uuidString.lowercased() }) {
    state = Mutex(State(snapshot: CoreTabsSnapshot(revision: 0, tabs: tabs, selectedId: selectedId)))
    self.makeID = makeID
  }

  public static func demo() -> PreviewCoreServices {
    PreviewCoreServices(
      tabs: [
        CoreTab(id: "demo-1", url: "https://ardia.dev/", title: "Ardia", isPrivate: false, lastActiveMs: 1),
        CoreTab(id: "demo-2", url: "https://developer.apple.com/", title: "Apple Developer", isPrivate: false, lastActiveMs: 2),
      ],
      selectedId: nil
    )
  }

  public var checkpointCount: Int { state.withLock { $0.checkpoints } }
  public var trimCount: Int { state.withLock { $0.trims } }

  public func validateExternalUrl(_ text: String, source: UrlSource) throws(CoreError) -> ValidatedUrl {
    try PreviewUrlGate.validate(text, source: source)
  }

  public func displayUrl(_ url: String) -> DisplayUrl {
    PreviewUrlGate.display(url)
  }

  public var tabsRevision: UInt64 {
    state.withLock { $0.snapshot.revision }
  }

  public func tabsSnapshot() -> CoreTabsSnapshot {
    state.withLock { $0.snapshot }
  }

  @discardableResult
  public func apply(_ action: CoreTabAction, nowMs: Int64) throws(CoreError) -> CoreTabsSnapshot {
    let newID = makeID()
    let result: Result<(CoreTabsSnapshot, [AsyncStream<CoreEvent>.Continuation]), CoreError> = state.withLock { state in
      guard !state.isClosed else { return .failure(.closed) }
      var snapshot = state.snapshot
      switch action {
      case .open(let url, let isPrivate, _):
        snapshot.tabs.append(CoreTab(id: newID, url: url, title: "", isPrivate: isPrivate, lastActiveMs: nowMs))
        snapshot.selectedId = newID
      case .select(let id):
        if let id, !snapshot.tabs.contains(where: { $0.id == id }) {
          return .failure(.invalidInput(field: "id", reason: .notAllowed))
        }
        snapshot.selectedId = id
      case .close(let id):
        snapshot.tabs.removeAll { $0.id == id }
        if snapshot.selectedId == id { snapshot.selectedId = nil }
      case .closeAll:
        snapshot.tabs.removeAll()
        snapshot.selectedId = nil
      }
      snapshot.revision += 1
      state.snapshot = snapshot
      return .success((snapshot, Array(state.continuations.values)))
    }
    switch result {
    case .failure(let error):
      throw error
    case .success(let (snapshot, listeners)):
      for listener in listeners { listener.yield(.tabsChanged(revision: snapshot.revision)) }
      return snapshot
    }
  }

  public func ingestOutbox() async throws(CoreError) -> UInt32 {
    if state.withLock({ $0.isClosed }) { throw .closed }
    return 0
  }

  public func checkpoint() async throws(CoreError) {
    let closed = state.withLock { state in
      if !state.isClosed { state.checkpoints += 1 }
      return state.isClosed
    }
    if closed { throw .closed }
  }

  public func trimMemory() {
    state.withLock { $0.trims += 1 }
  }

  public func close() async {
    let listeners = state.withLock { state in
      state.isClosed = true
      defer { state.continuations.removeAll() }
      return Array(state.continuations.values)
    }
    for listener in listeners { listener.finish() }
  }

  public func events() -> AsyncStream<CoreEvent> {
    let (stream, continuation) = AsyncStream.makeStream(of: CoreEvent.self, bufferingPolicy: .bufferingNewest(64))
    let key = UUID()
    let closed = state.withLock { state in
      if !state.isClosed { state.continuations[key] = continuation }
      return state.isClosed
    }
    if closed {
      continuation.finish()
    } else {
      continuation.onTermination = { [weak self] _ in
        self?.state.withLock { _ = $0.continuations.removeValue(forKey: key) }
      }
    }
    return stream
  }
}

extension PreviewCoreServices: CoreNavigationServices {
  public func commitNavigation(_ commit: CoreNavigationCommit) async throws(CoreError) -> CoreNavigationOutcome {
    let result: Result<(CoreNavigationOutcome, [AsyncStream<CoreEvent>.Continuation]), CoreError> = state.withLock { state in
      guard !state.isClosed else { return .failure(.closed) }
      guard let index = state.snapshot.tabs.firstIndex(where: { $0.id == commit.tabId }) else {
        return .failure(.invalidInput(field: "tabId", reason: .notAllowed))
      }
      var tab = state.snapshot.tabs[index]
      let title = commit.title.isEmpty ? tab.title : commit.title
      guard tab.url != commit.url || tab.title != title else {
        return .success((CoreNavigationOutcome(revision: state.snapshot.revision, tabChanged: false), []))
      }
      tab.url = commit.url
      tab.title = title
      state.snapshot.tabs[index] = tab
      state.snapshot.revision += 1
      return .success((CoreNavigationOutcome(revision: state.snapshot.revision, tabChanged: true), Array(state.continuations.values)))
    }
    switch result {
    case .failure(let error):
      throw error
    case .success(let (outcome, listeners)):
      for listener in listeners { listener.yield(.tabsChanged(revision: outcome.revision)) }
      return outcome
    }
  }

  public func contentRules(bundledDir: String?, lists: [CoreFilterList]) async throws(CoreError) -> (any CoreContentRules)? {
    nil
  }
}
