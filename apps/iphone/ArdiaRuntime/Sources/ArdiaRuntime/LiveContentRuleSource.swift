import ArdiaShell
import ArdiaWeb
import Foundation

public final class LiveContentRuleSource: ContentRuleSource {
  static let myFiltersId = "my-filters"

  private let runtime: CoreRuntime
  private let bundledDirectory: URL?
  private let lists: () async -> [CoreFilterList]
  private let exemptHosts: () -> [String]
  private var rules: (any CoreContentRules)?

  init(runtime: CoreRuntime, bundledDirectory: URL?, lists: @escaping () async -> [CoreFilterList], exemptHosts: @escaping () -> [String]) {
    self.runtime = runtime
    self.bundledDirectory = bundledDirectory
    self.lists = lists
    self.exemptHosts = exemptHosts
  }

  public var storePrefix: String? { rules?.prefix }

  public func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec] {
    guard await runtime.openedClient() != nil else {
      rules = nil
      return []
    }
    let wanted = await lists()
    guard !wanted.isEmpty else {
      rules = nil
      return []
    }
    do {
      rules = try await runtime.contentRules(bundledDir: bundledDirectory?.path(percentEncoded: false), lists: wanted)
    } catch {
      return []
    }
    return (rules?.chunks() ?? []).compactMap { ContentRuleListSpec(identifier: $0.identifier, version: $0.version, json: "") }
  }

  public func json(for identifier: String) async -> String? {
    rules?.json(identifier: identifier)
  }

  public func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool {
    guard let host, !host.isEmpty else { return true }
    return SiteBlockers(host: host, trustedHosts: exemptHosts()).enabled
  }

  func ruleCount(for listId: String) -> Int? {
    guard let chunks = rules?.chunks().filter({ $0.listId == listId }), !chunks.isEmpty else { return nil }
    return Int(clamping: chunks.reduce(UInt64(0)) { $0 + $1.ruleCount })
  }
}
