import ArdiaShell
import Foundation

public final class CoreContentRuleSource: ContentRuleSource {
  private let core: any CoreServices
  private let bundledDirectory: URL?
  private let lists: () -> [CoreFilterList]
  private var rules: (any CoreContentRules)?

  public init(core: any CoreServices, bundledDirectory: URL?, lists: @escaping () -> [CoreFilterList]) {
    self.core = core
    self.bundledDirectory = bundledDirectory
    self.lists = lists
  }

  public var storePrefix: String? { rules?.prefix }

  public func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec] {
    let wanted = lists()
    guard !wanted.isEmpty, let navigation = core.navigation else {
      rules = nil
      return []
    }
    do {
      rules = try await navigation.contentRules(bundledDir: bundledDirectory?.path(percentEncoded: false), lists: wanted)
    } catch {
      return []
    }
    return (rules?.chunks() ?? []).compactMap { ContentRuleListSpec(identifier: $0.identifier, version: $0.version, json: "") }
  }

  public func json(for identifier: String) async -> String? {
    rules?.json(identifier: identifier)
  }

  public func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool { true }
}
