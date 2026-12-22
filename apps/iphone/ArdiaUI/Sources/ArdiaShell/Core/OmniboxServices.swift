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

public nonisolated enum OmniboxScopeKind: Hashable, Sendable {
  case engine
  case site
  case history
  case provider
}

public nonisolated struct OmniboxScope: Hashable, Sendable {
  public var kind: OmniboxScopeKind
  public var name: String
  public var host: String
  public var url: String
  public var engineId: String?
  public var customSiteId: String?
  public var brandColor: String?

  public init(
    kind: OmniboxScopeKind, name: String, host: String, url: String, engineId: String? = nil, customSiteId: String? = nil,
    brandColor: String? = nil
  ) {
    self.kind = kind
    self.name = name
    self.host = host
    self.url = url
    self.engineId = engineId
    self.customSiteId = customSiteId
    self.brandColor = brandColor
  }
}

public nonisolated struct OmniboxSiteSearch: Hashable, Sendable, Identifiable {
  public var id: String
  public var name: String
  public var keyword: String
  public var url: String
  public var host: String
  public var brandColor: String?

  public init(id: String, name: String, keyword: String, url: String, host: String, brandColor: String? = nil) {
    self.id = id
    self.name = name
    self.keyword = keyword
    self.url = url
    self.host = host
    self.brandColor = brandColor
  }
}

public nonisolated enum OmniboxSiteSearchSave: Hashable, Sendable {
  case saved(OmniboxSiteSearch)
  case refused(String)
}

public nonisolated enum OmniboxSiteSearchCopy {
  public static let unavailable = String(localized: "Site searches aren’t available right now.")
}

public nonisolated protocol OmniboxServices: AnyObject, Sendable {
  var remoteSuggestionsEnabled: Bool { get }
  func classify(_ text: String) -> OmniboxInput
  func resolve(_ text: String) -> String
  func currentEngine() -> OmniboxEngine
  func remoteRequest(_ query: String) -> String?
  func remoteAnswered(_ request: String, status: Int)
  func parseRemote(_ body: Data) -> OmniboxRemote
  func suggestWarm(_ query: String, options: OmniboxSuggestOptions) -> OmniboxResult?
  func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult
  func idle(limit: Int) async -> OmniboxIdle
  func forgetSearch(_ query: String) async throws(CoreError)
  func siteSearches() -> [OmniboxSiteSearch]
  func saveSiteSearch(id: String?, name: String, keyword: String, url: String, brandColor: String) throws(CoreError) -> OmniboxSiteSearchSave
  func removeSiteSearch(id: String) throws(CoreError) -> Bool
  func keywordScope(_ text: String) -> OmniboxScope?
  func offeredScope(typed: String, completion: String) -> OmniboxScope?
  func scopedSearchURL(_ scope: OmniboxScope, query: String) -> String?
}

nonisolated extension OmniboxServices {
  public func suggestWarm(_ query: String, options: OmniboxSuggestOptions) -> OmniboxResult? { nil }
  public func siteSearches() -> [OmniboxSiteSearch] { [] }
  public func saveSiteSearch(id: String?, name: String, keyword: String, url: String, brandColor: String) throws(CoreError) -> OmniboxSiteSearchSave {
    .refused(OmniboxSiteSearchCopy.unavailable)
  }
  public func removeSiteSearch(id: String) throws(CoreError) -> Bool { false }
  public func keywordScope(_ text: String) -> OmniboxScope? { nil }
  public func offeredScope(typed: String, completion: String) -> OmniboxScope? { nil }
  public func scopedSearchURL(_ scope: OmniboxScope, query: String) -> String? { nil }
}

extension CoreServices {
  public var omnibox: (any OmniboxServices)? { nil }
}
