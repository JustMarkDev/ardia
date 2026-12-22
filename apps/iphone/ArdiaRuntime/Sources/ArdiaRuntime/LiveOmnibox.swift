import ArdiaCoreKit
import ArdiaShell
import Foundation

public nonisolated final class LiveOmnibox: OmniboxServices, SpaceIdleSource {
  private let runtime: CoreRuntime

  public init(runtime: CoreRuntime) {
    self.runtime = runtime
  }

  public var remoteSuggestionsEnabled: Bool { runtime.remoteSuggestionsEnabled }

  public func classify(_ text: String) -> OmniboxInput {
    guard let client = runtime.client else { return .search(text) }
    switch client.omnibox.classify(text: text) {
    case .url(let url): return .url(url)
    case .search(let query): return .search(query)
    }
  }

  public func resolve(_ text: String) -> String {
    runtime.client?.omnibox.resolve(text: text) ?? ""
  }

  public func currentEngine() -> OmniboxEngine {
    guard let engine = runtime.client?.omnibox.currentEngine() else { return OmniboxEngine(id: "google", name: "Google") }
    return OmniboxEngine(id: engine.id, name: engine.name)
  }

  public func remoteRequest(_ query: String) -> String? {
    guard remoteSuggestionsEnabled else { return nil }
    return runtime.client?.omnibox.remoteRequest(query: query)
  }

  public func remoteAnswered(_ request: String, status: Int) {
    runtime.client?.omnibox.remoteAnswered(url: request, status: UInt16(clamping: status))
  }

  public func parseRemote(_ body: Data) -> OmniboxRemote {
    guard let client = runtime.client else { return .none }
    return CoreMapping.remote(client.omnibox.parseRemote(body: body))
  }

  private func mobileOptions(_ options: OmniboxSuggestOptions) -> SuggestOptions {
    SuggestOptions(
      limit: min(options.limit, 32),
      nowMs: options.nowMs,
      currentTabId: options.currentTabId,
      currentUrl: options.currentUrl,
      preventInline: options.preventInline,
      remote: CoreMapping.remote(options.remote)
    )
  }

  public func suggestWarm(_ query: String, options: OmniboxSuggestOptions) -> OmniboxResult? {
    guard let client = runtime.client else { return nil }
    guard let result = client.suggestWarm(query, options: mobileOptions(options)) else { return nil }
    return OmniboxResult(items: result.items.map(CoreMapping.suggestion), completion: result.completion)
  }

  public func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(ArdiaShell.CoreError) -> OmniboxResult {
    if Task.isCancelled { throw .cancelled }
    let mobile = mobileOptions(options)
    if let client = runtime.client, let result = client.suggestWarm(query, options: mobile) {
      return OmniboxResult(items: result.items.map(CoreMapping.suggestion), completion: result.completion)
    }
    guard let client = await runtime.openedClient() else { throw .closed }
    do {
      let result = try await client.suggest(query, options: mobile)
      return OmniboxResult(items: result.items.map(CoreMapping.suggestion), completion: result.completion)
    } catch {
      throw CoreMapping.error(error)
    }
  }

  static let searchedRows: UInt32 = 400

  public func idle(limit: Int) async -> OmniboxIdle {
    await idle(limit: limit, space: nil)
  }

  public func idle(limit: Int, space: String?) async -> OmniboxIdle {
    var idle = runtime.syncView.map { Self.idle(from: $0, limit: limit, space: space) } ?? .empty
    idle.recentSearches = await recentSearches()
    return idle
  }

  func searchedVisits() async -> [SearchHistoryVisit] {
    guard let client = await runtime.openedClient(), let rows = try? await client.historySummary(limit: Self.searchedRows) else { return [] }
    return rows.map { SearchHistoryVisit(url: $0.url, lastVisitMs: $0.lastVisitMs) }
  }

  func recentSearches() async -> [String] {
    SearchHistoryQuery.recent(await searchedVisits())
  }

  nonisolated static func idle(from view: SyncView, limit: Int, space: String? = nil) -> OmniboxIdle {
    let limit = max(0, min(limit, 64))
    let profile = space.flatMap { space in view.profiles.first { $0.syncId == space } } ?? view.profiles.first(where: \.isDefault) ?? view.profiles.first
    let macTabs =
      profile?.deviceTabs
      .filter { $0.kind == .mac }
      .flatMap { device in device.tabs.map { OmniboxMacTab(url: $0.url, title: $0.title, device: device.deviceName) } } ?? []
    let pins =
      profile?.pinned.tiles.compactMap { tile -> OmniboxPin? in
        if let folder = tile.folder {
          return OmniboxPin(id: tile.tab.key, title: tile.tab.title, kind: .folder(links: folder.map { OmniboxRemoteSite(url: $0.url, title: $0.title) }))
        }
        return OmniboxPin(id: tile.tab.key, title: tile.tab.title, kind: .link(url: tile.tab.url))
      } ?? []
    return OmniboxIdle(recentSearches: [], macTabs: Array(macTabs.prefix(limit)), pins: Array(pins.prefix(limit)))
  }

  public func forgetSearch(_ query: String) async throws(ArdiaShell.CoreError) {
    guard let client = await runtime.openedClient() else { throw .closed }
    let resolved = client.omnibox.resolve(text: query)
    var urls = SearchHistoryQuery.urls(matching: query, in: await searchedVisits())
    if !resolved.isEmpty, !urls.contains(resolved) { urls.append(resolved) }
    guard !urls.isEmpty else { return }
    do {
      _ = try await client.history.deleteUrls(urls: urls, scope: .everywhere)
    } catch {
      throw CoreMapping.error(folding: error)
    }
  }

  public func siteSearches() -> [OmniboxSiteSearch] {
    runtime.client?.omnibox.siteSearches().map(Self.siteSearch) ?? []
  }

  public func saveSiteSearch(id: String?, name: String, keyword: String, url: String, brandColor: String) throws(ArdiaShell.CoreError) -> OmniboxSiteSearchSave {
    guard let client = runtime.client else { throw .closed }
    do {
      switch try client.omnibox.saveSiteSearch(id: id, name: name, keyword: keyword, url: url, brandColor: brandColor) {
      case .saved(let search): return .saved(Self.siteSearch(search))
      case .refused(let message): return .refused(message)
      }
    } catch {
      throw CoreMapping.error(folding: error)
    }
  }

  public func removeSiteSearch(id: String) throws(ArdiaShell.CoreError) -> Bool {
    guard let client = runtime.client else { throw .closed }
    do {
      return try client.omnibox.removeSiteSearch(id: id)
    } catch {
      throw CoreMapping.error(folding: error)
    }
  }

  public func keywordScope(_ text: String) -> OmniboxScope? {
    runtime.client?.omnibox.keywordSearchScope(text: text).map(Self.scope)
  }

  public func offeredScope(typed: String, completion: String) -> OmniboxScope? {
    runtime.client?.omnibox.offeredSearchScope(typed: typed, completion: completion).map(Self.scope)
  }

  public func scopedSearchURL(_ scope: OmniboxScope, query: String) -> String? {
    runtime.client?.omnibox.scopedSearchUrl(scope: Self.mobileScope(scope), query: query)
  }

  nonisolated static func siteSearch(_ info: SiteSearchInfo) -> OmniboxSiteSearch {
    OmniboxSiteSearch(id: info.id, name: info.name, keyword: info.keyword, url: info.url, host: info.host, brandColor: info.brandColor)
  }

  nonisolated static func scope(_ info: SearchScopeInfo) -> OmniboxScope {
    let kind: OmniboxScopeKind =
      switch info.kind {
      case .engine: .engine
      case .site: .site
      case .history: .history
      case .provider: .provider
      }
    return OmniboxScope(
      kind: kind, name: info.name, host: info.host, url: info.url, engineId: info.engineId, customSiteId: info.customSiteId,
      brandColor: info.brandColor)
  }

  nonisolated static func mobileScope(_ scope: OmniboxScope) -> SearchScopeInfo {
    let kind: SearchScopeKind =
      switch scope.kind {
      case .engine: .engine
      case .site: .site
      case .history: .history
      case .provider: .provider
      }
    return SearchScopeInfo(
      kind: kind, name: scope.name, host: scope.host, url: scope.url, engineId: scope.engineId, customSiteId: scope.customSiteId,
      brandColor: scope.brandColor)
  }
}
