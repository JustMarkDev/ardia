#if canImport(WebKit)
import Foundation
import WebKit

public final class ContentBlocker {
  public static let defaultReadyTimeout: Duration = .seconds(1)

  public var source: any ContentRuleSource {
    didSet {
      guard oldValue !== source else { return }
      refreshGeneration &+= 1
      isReady = source is NoContentRules
      if isReady { finishWaiters() }
    }
  }
  public var readyTimeout: Duration
  public private(set) var isReady: Bool
  private var refreshGeneration: UInt64 = 0
  private var compiled: [String: WKContentRuleList] = [:]
  private var current: [ContentRuleListSpec] = []
  private var installedOn: [ObjectIdentifier: (controller: WKUserContentController, enabled: Bool)] = [:]
  private var waiters: [UUID: CheckedContinuation<Void, Never>] = [:]

  public init(source: any ContentRuleSource = NoContentRules(), readyTimeout: Duration = defaultReadyTimeout) {
    self.source = source
    self.readyTimeout = readyTimeout
    self.isReady = source is NoContentRules
  }

  public func waitUntilReady(timeout: Duration? = nil) async {
    let limit = timeout ?? readyTimeout
    guard !isReady, limit > .zero else { return }
    let id = UUID()
    var timer: Task<Void, Never>?
    await withTaskCancellationHandler {
      await withCheckedContinuation { continuation in
        if isReady || Task.isCancelled {
          continuation.resume()
          return
        }
        waiters[id] = continuation
        timer = Task { [weak self] in
          try? await Task.sleep(for: limit)
          self?.resumeWaiter(id)
        }
      }
    } onCancel: {
      Task { @MainActor [weak self] in
        self?.resumeWaiter(id)
      }
    }
    timer?.cancel()
  }

  public func refresh(isPrivate: Bool) async {
    refreshGeneration &+= 1
    let generation = refreshGeneration
    let activeSource = source
    func isCurrent() -> Bool {
      generation == refreshGeneration && activeSource === source && !Task.isCancelled
    }
    defer {
      if isCurrent() { markReady() }
    }
    let specs = await activeSource.ruleLists(isPrivate: isPrivate)
    guard isCurrent(), let store = WKContentRuleListStore.default() else { return }
    var lists: [String: WKContentRuleList] = [:]
    for spec in specs {
      guard isCurrent() else { return }
      if let ready = compiled[spec.storeIdentifier] {
        lists[spec.storeIdentifier] = ready
      } else if let found = try? await store.contentRuleList(forIdentifier: spec.storeIdentifier) {
        lists[spec.storeIdentifier] = found
      } else if let json = spec.json.isEmpty ? await activeSource.json(for: spec.identifier) : spec.json,
        json.utf8.count <= ContentRuleListSpec.longestJSON,
        let made = try? await store.compileContentRuleList(forIdentifier: spec.storeIdentifier, encodedContentRuleList: json)
      {
        lists[spec.storeIdentifier] = made
      }
    }
    guard isCurrent() else { return }
    if let prefix = activeSource.storePrefix, !prefix.isEmpty, let stored = await store.availableIdentifiers() {
      guard isCurrent() else { return }
      for stale in stored where stale.hasPrefix(prefix) && lists[stale] == nil {
        guard isCurrent() else { return }
        try? await store.removeContentRuleList(forIdentifier: stale)
      }
    }
    guard isCurrent() else { return }
    compiled = lists
    current = specs.filter { lists[$0.storeIdentifier] != nil }
    for entry in installedOn.values {
      apply(to: entry.controller, enabled: entry.enabled)
    }
  }

  private func resumeWaiter(_ id: UUID) {
    waiters.removeValue(forKey: id)?.resume()
  }

  private func markReady() {
    guard !isReady else { return }
    isReady = true
    finishWaiters()
  }

  private func finishWaiters() {
    let pending = waiters
    waiters.removeAll()
    for continuation in pending.values {
      continuation.resume()
    }
  }

  public func prepare(_ controller: WKUserContentController, forHost host: String?, isPrivate: Bool) {
    let enabled = source.blockersEnabled(forHost: host, isPrivate: isPrivate)
    let key = ObjectIdentifier(controller)
    if let entry = installedOn[key], entry.enabled == enabled { return }
    installedOn[key] = (controller, enabled)
    apply(to: controller, enabled: enabled)
  }

  public func forget(_ controller: WKUserContentController) {
    installedOn[ObjectIdentifier(controller)] = nil
  }

  func installedRuleIdentifiers(on controller: WKUserContentController) -> [String] {
    guard let entry = installedOn[ObjectIdentifier(controller)], entry.enabled else { return [] }
    return current.map(\.storeIdentifier)
  }

  private func apply(to controller: WKUserContentController, enabled: Bool) {
    controller.removeAllContentRuleLists()
    guard enabled else { return }
    for spec in current {
      if let list = compiled[spec.storeIdentifier] { controller.add(list) }
    }
  }
}
#endif
