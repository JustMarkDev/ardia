import Foundation

public nonisolated enum OmniboxInput: Hashable, Sendable {
  case url(String)
  case search(String)
}

public nonisolated enum OmniboxSuggestion: Hashable, Sendable {
  case page(key: String, url: String, title: String, favicon: String?, tabId: String?)
  case search(key: String, query: String, url: String, engine: String, suggested: Bool, bang: Bool)
  case calc(key: String, expression: String, value: String, url: String)

  public var key: String {
    switch self {
    case .page(let key, _, _, _, _), .search(let key, _, _, _, _, _), .calc(let key, _, _, _): key
    }
  }
}

public nonisolated struct OmniboxRemoteSite: Hashable, Sendable {
  public var url: String
  public var title: String

  public init(url: String, title: String) {
    self.url = url
    self.title = title
  }
}

public nonisolated struct OmniboxRemote: Hashable, Sendable {
  public var queries: [String]
  public var sites: [OmniboxRemoteSite]

  public init(queries: [String] = [], sites: [OmniboxRemoteSite] = []) {
    self.queries = queries
    self.sites = sites
  }

  public static let none = OmniboxRemote()
  public var isEmpty: Bool { queries.isEmpty && sites.isEmpty }
}

public nonisolated struct OmniboxSuggestOptions: Hashable, Sendable {
  public var limit: UInt32
  public var nowMs: Int64
  public var currentTabId: String?
  public var currentUrl: String?
  public var preventInline: Bool
  public var remote: OmniboxRemote

  public init(limit: UInt32, nowMs: Int64, currentTabId: String? = nil, currentUrl: String? = nil, preventInline: Bool = false, remote: OmniboxRemote = .none) {
    self.limit = limit
    self.nowMs = nowMs
    self.currentTabId = currentTabId
    self.currentUrl = currentUrl
    self.preventInline = preventInline
    self.remote = remote
  }
}

public nonisolated struct OmniboxResult: Hashable, Sendable {
  public var items: [OmniboxSuggestion]
  public var completion: String

  public init(items: [OmniboxSuggestion], completion: String = "") {
    self.items = items
    self.completion = completion
  }

  public static let empty = OmniboxResult(items: [])
}

public nonisolated struct OmniboxEngine: Hashable, Sendable {
  public var id: String
  public var name: String

  public init(id: String, name: String) {
    self.id = id
    self.name = name
  }
}

public nonisolated struct OmniboxMacTab: Hashable, Sendable {
  public var url: String
  public var title: String
  public var device: String

  public init(url: String, title: String, device: String) {
    self.url = url
    self.title = title
    self.device = device
  }
}

public nonisolated struct OmniboxPin: Hashable, Sendable, Identifiable {
  public enum Kind: Hashable, Sendable {
    case link(url: String)
    case folder(links: [OmniboxRemoteSite])
  }

  public var id: String
  public var title: String
  public var kind: Kind

  public init(id: String, title: String, kind: Kind) {
    self.id = id
    self.title = title
    self.kind = kind
  }
}

public nonisolated struct OmniboxIdle: Hashable, Sendable {
  public var recentSearches: [String]
  public var macTabs: [OmniboxMacTab]
  public var pins: [OmniboxPin]

  public init(recentSearches: [String] = [], macTabs: [OmniboxMacTab] = [], pins: [OmniboxPin] = []) {
    self.recentSearches = recentSearches
    self.macTabs = macTabs
    self.pins = pins
  }

  public static let empty = OmniboxIdle()
}

public nonisolated protocol OmniboxServices: AnyObject, Sendable {
  var remoteSuggestionsEnabled: Bool { get }
  func classify(_ text: String) -> OmniboxInput
  func resolve(_ text: String) -> String
  func currentEngine() -> OmniboxEngine
  func remoteRequest(_ query: String) -> String?
  func parseRemote(_ body: Data) -> OmniboxRemote
  func suggestWarm(_ query: String, options: OmniboxSuggestOptions) -> OmniboxResult?
  func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult
  func idle(limit: Int) async -> OmniboxIdle
  func forgetSearch(_ query: String) async throws(CoreError)
}

nonisolated extension OmniboxServices {
  public func suggestWarm(_ query: String, options: OmniboxSuggestOptions) -> OmniboxResult? { nil }
}

extension CoreServices {
  public var omnibox: (any OmniboxServices)? { nil }
}
