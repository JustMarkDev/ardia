import Foundation

nonisolated public enum CoreTransition: Hashable, Sendable {
  case typed
  case link
  case backForward
  case formSubmit
  case restored
  case other
}

nonisolated public struct CoreNavigationCommit: Hashable, Sendable {
  public var tabId: String
  public var navigationId: UInt64
  public var url: String
  public var title: String
  public var faviconUrl: String?
  public var transition: CoreTransition
  public var canGoBack: Bool
  public var canGoForward: Bool
  public var committedMs: Int64

  public init(
    tabId: String, navigationId: UInt64, url: String, title: String, faviconUrl: String?, transition: CoreTransition,
    canGoBack: Bool, canGoForward: Bool, committedMs: Int64
  ) {
    self.tabId = tabId
    self.navigationId = navigationId
    self.url = url
    self.title = title
    self.faviconUrl = faviconUrl
    self.transition = transition
    self.canGoBack = canGoBack
    self.canGoForward = canGoForward
    self.committedMs = committedMs
  }
}

nonisolated public struct CoreNavigationOutcome: Hashable, Sendable {
  public var revision: UInt64
  public var tabChanged: Bool

  public init(revision: UInt64, tabChanged: Bool) {
    self.revision = revision
    self.tabChanged = tabChanged
  }
}

nonisolated public enum CoreFilterListSource: Hashable, Sendable {
  case bundled
  case filters(text: String)
}

nonisolated public struct CoreFilterList: Hashable, Sendable {
  public var id: String
  public var source: CoreFilterListSource

  public init(id: String, source: CoreFilterListSource) {
    self.id = id
    self.source = source
  }
}

nonisolated public struct CoreContentRuleChunk: Hashable, Sendable {
  public var listId: String
  public var identifier: String
  public var version: String
  public var ruleCount: UInt64

  public init(listId: String, identifier: String, version: String, ruleCount: UInt64) {
    self.listId = listId
    self.identifier = identifier
    self.version = version
    self.ruleCount = ruleCount
  }
}

public nonisolated protocol CoreContentRules: AnyObject, Sendable {
  var prefix: String { get }
  func chunks() -> [CoreContentRuleChunk]
  func json(identifier: String) -> String?
}

public nonisolated protocol CoreNavigationServices: AnyObject, Sendable {
  func commitNavigation(_ commit: CoreNavigationCommit) async throws(CoreError) -> CoreNavigationOutcome
  func contentRules(bundledDir: String?, lists: [CoreFilterList]) async throws(CoreError) -> (any CoreContentRules)?
}

extension CoreServices {
  public var navigation: (any CoreNavigationServices)? { self as? any CoreNavigationServices }
}
