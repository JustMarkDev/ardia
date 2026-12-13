#if canImport(WebKit)
import Foundation
import WebKit

public final class ContentBlocker {
  public var source: any ContentRuleSource
  private var compiled: [String: WKContentRuleList] = [:]
  private var current: [ContentRuleListSpec] = []
  private var installedOn: [ObjectIdentifier: (controller: WKUserContentController, enabled: Bool)] = [:]

  public init(source: any ContentRuleSource = NoContentRules()) {
    self.source = source
  }

  public func refresh(isPrivate: Bool) async {
    let specs = await source.ruleLists(isPrivate: isPrivate)
    guard let store = WKContentRuleListStore.default() else { return }
    var lists: [String: WKContentRuleList] = [:]
    for spec in specs {
      if let ready = compiled[spec.storeIdentifier] {
        lists[spec.storeIdentifier] = ready
      } else if let found = try? await store.contentRuleList(forIdentifier: spec.storeIdentifier) {
        lists[spec.storeIdentifier] = found
      } else if let json = spec.json.isEmpty ? await source.json(for: spec.identifier) : spec.json,
        json.utf8.count <= ContentRuleListSpec.longestJSON,
        let made = try? await store.compileContentRuleList(forIdentifier: spec.storeIdentifier, encodedContentRuleList: json)
      {
        lists[spec.storeIdentifier] = made
      }
    }
    if let prefix = source.storePrefix, !prefix.isEmpty, let stored = await store.availableIdentifiers() {
      for stale in stored where stale.hasPrefix(prefix) && lists[stale] == nil {
        try? await store.removeContentRuleList(forIdentifier: stale)
      }
    }
    compiled = lists
    current = specs.filter { lists[$0.storeIdentifier] != nil }
    for entry in installedOn.values {
      apply(to: entry.controller, enabled: entry.enabled)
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

  private func apply(to controller: WKUserContentController, enabled: Bool) {
    controller.removeAllContentRuleLists()
    guard enabled else { return }
    for spec in current {
      if let list = compiled[spec.storeIdentifier] { controller.add(list) }
    }
  }
}
#endif
