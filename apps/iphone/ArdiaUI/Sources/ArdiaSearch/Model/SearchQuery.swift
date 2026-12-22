import ArdiaShell
import Foundation
import Observation

nonisolated public struct SearchContext: Hashable, Sendable {
  public struct CurrentPage: Hashable, Sendable {
    public var url: String
    public var title: String
    public var tabID: String?

    public init(url: String, title: String, tabID: String?) {
      self.url = url
      self.title = title
      self.tabID = tabID
    }
  }

  public var currentPage: CurrentPage?
  public var browseForMeAvailable: Bool

  public init(currentPage: CurrentPage? = nil, browseForMeAvailable: Bool = false) {
    self.currentPage = currentPage
    self.browseForMeAvailable = browseForMeAvailable
  }
}

@Observable
public final class SearchQuery {
  public typealias Sleep = @Sendable (Duration) async throws -> Void

  public private(set) var text = ""
  public private(set) var completion = ""
  public private(set) var rows: [SearchRow] = []
  public private(set) var incognito: Bool
  public private(set) var pasteOffer: PasteOffer?
  public private(set) var idle = OmniboxIdle.empty
  public private(set) var scope: OmniboxScope?
  public private(set) var offeredScope: OmniboxScope?
  public var highlighted: Int?

  @ObservationIgnored public private(set) var remoteFetches = 0
  @ObservationIgnored public private(set) var publishedGenerations: [Int] = []
  @ObservationIgnored public let context: SearchContext

  @ObservationIgnored private let makeSettingsSearch: () -> (any SettingsSearching)?
  @ObservationIgnored private lazy var settingsSearch = makeSettingsSearch()
  @ObservationIgnored private let core: any CoreServices
  @ObservationIgnored private let omnibox: any OmniboxServices
  @ObservationIgnored private let fetcher: any SuggestionFetching
  @ObservationIgnored private let pasteboard: any PasteboardReading
  @ObservationIgnored private let sleep: Sleep
  @ObservationIgnored private let nowMs: () -> Int64
  @ObservationIgnored private var work: Task<Void, Never>?
  @ObservationIgnored private var generation = 0
  @ObservationIgnored private var scopeFrom = ""

  public init(
    core: any CoreServices,
    makeSettingsSearch: @escaping () -> (any SettingsSearching)? = { nil },
    omnibox: (any OmniboxServices)? = nil,
    fetcher: any SuggestionFetching = URLSessionSuggestionFetcher(),
    pasteboard: any PasteboardReading = SystemPasteboard(),
    context: SearchContext = SearchContext(),
    incognito: Bool = false,
    sleep: @escaping Sleep = { try await Task.sleep(for: $0) },
    nowMs: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) }
  ) {
    self.core = core
    self.makeSettingsSearch = makeSettingsSearch
    self.omnibox = omnibox ?? core.omnibox ?? FallbackOmnibox(core: core)
    self.fetcher = fetcher
    self.pasteboard = pasteboard
    self.context = context
    self.incognito = incognito
    self.sleep = sleep
    self.nowMs = nowMs
    rows = idleRows()
  }

  public var trimmedText: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

  public var showsPins: Bool { !incognito && scope == nil && context.currentPage == nil && trimmedText.isEmpty && !idle.pins.isEmpty }

  public var showsIncognitoCaption: Bool { incognito && scope == nil && trimmedText.isEmpty && rows.isEmpty }

  public var placeholder: String {
    scope.map { String(localized: "Search \($0.name)") } ?? SearchFieldCopy.placeholder
  }

  public var engineName: String { omnibox.currentEngine().name }

  public func start() async {
    async let loadedIdle = omnibox.idle(limit: SearchTiming.idleLimit)
    let offer = await pasteboard.detect()
    guard !Task.isCancelled else { return }
    pasteOffer = offer
    refreshIdleRows()
    let loaded = await loadedIdle
    guard !Task.isCancelled else { return }
    idle = loaded
    refreshIdleRows()
  }

  private func refreshIdleRows() {
    guard scope == nil, trimmedText.isEmpty else { return }
    let selected = highlighted.flatMap { rows.indices.contains($0) ? rows[$0].id : nil }
    rows = idleRows()
    highlighted = selected.flatMap { id in rows.firstIndex { $0.id == id } }
  }

  public func update(_ newText: String, isDeletion: Bool = false, isPaste: Bool = false) {
    let clamped = SearchInput.clamp(newText, toUTF8: SearchInput.longestQuery)
    if scope == nil, !isDeletion, !isPaste, let keyword = SearchScopeEntry.keywordBySpace(typed: text, next: clamped), let found = omnibox.keywordScope(keyword) {
      enter(found, from: clamped)
      return
    }
    let wasIdle = trimmedText.isEmpty
    let carried = InlineCompletion.carry(completion, from: text, to: clamped, isDeletion: isDeletion)
    text = clamped
    if wasIdle, !trimmedText.isEmpty { rows = [] }
    highlighted = nil
    completion = scope == nil ? carried : ""
    refresh(preventInline: isDeletion)
    reoffer()
  }

  @discardableResult
  public func acceptOfferedScope() -> Bool {
    guard scope == nil, let offeredScope else { return false }
    enter(offeredScope, from: text + completion)
    return true
  }

  @discardableResult
  public func leaveScope() -> Bool {
    guard scope != nil else { return false }
    let restored = scopeFrom
    scope = nil
    scopeFrom = ""
    text = ""
    completion = ""
    update(restored, isDeletion: true)
    return true
  }

  private func enter(_ found: OmniboxScope, from: String) {
    work?.cancel()
    work = nil
    generation += 1
    scope = found
    scopeFrom = from
    offeredScope = nil
    text = ""
    completion = ""
    highlighted = nil
    rows = []
  }

  private func reoffer() {
    let typed = trimmedText
    guard scope == nil, !typed.isEmpty, !SearchInput.isBlocked(typed) else {
      if offeredScope != nil { offeredScope = nil }
      return
    }
    let next = omnibox.offeredScope(typed: text, completion: completion)
    if next != offeredScope { offeredScope = next }
  }

  @discardableResult
  public func acceptCompletion() -> Bool {
    guard !completion.isEmpty else { return false }
    update(text + completion)
    return true
  }

  @discardableResult
  public func dismissCompletion() -> Bool {
    guard !completion.isEmpty else { return false }
    completion = ""
    refresh(preventInline: true)
    reoffer()
    return true
  }

  public func setIncognito(_ on: Bool) {
    guard incognito != on else { return }
    incognito = on
    highlighted = nil
    refresh(preventInline: completion.isEmpty)
  }

  public func cancel() {
    work?.cancel()
    work = nil
    generation += 1
  }

  public func moveHighlight(up: Bool, rowsBelowField: Bool = false) {
    guard !rows.isEmpty else { return }
    let away = rowsBelowField ? !up : up
    switch (highlighted, away) {
    case (nil, true): highlighted = 0
    case (nil, false): break
    case (let index?, true): highlighted = min(index + 1, rows.count - 1)
    case (0, false): highlighted = nil
    case (let index?, false): highlighted = index - 1
    }
  }

  public func commitTyped() -> SearchOutcome {
    if let highlighted, rows.indices.contains(highlighted) { return commit(rows[highlighted]) }
    if let scope { return openScoped(scope, query: SearchInput.typed(text)) }
    let full = SearchInput.typed(text + completion)
    guard !full.isEmpty else { return .nothing }
    return open(text: full, source: .typed)
  }

  public func commit(_ row: SearchRow) -> SearchOutcome {
    switch row.kind {
    case .query(let query, let url, _, _):
      if !url.isEmpty, let validated = validate(url, source: .typed) { return .open(validated, incognito: incognito) }
      return open(text: query, source: .typed)
    case .page(let url, _, let tabID):
      if let tabID { return .switchTab(id: tabID) }
      return validate(url, source: .typed).map { .open($0, incognito: incognito) } ?? .refused
    case .macTab(let url, _, _):
      return validate(url, source: .sync).map { .open($0, incognito: incognito) } ?? .refused
    case .calculator(_, let value):
      return .copy(value)
    case .paste:
      guard let raw = pasteboard.read() else { return .nothing }
      let pasted = SearchInput.pasted(raw)
      guard !pasted.isEmpty else { return .nothing }
      return open(text: pasted, source: .pasted)
    case .settings(let result):
      return .settings(page: result.page)
    case .browseForMe(let query):
      return .browseForMe(query)
    case .currentPage(let url, _):
      return .fillField(url)
    }
  }

  public func searchURL(for query: String) -> ValidatedUrl? {
    guard !SearchInput.isBlocked(query) else { return nil }
    return validate(omnibox.resolve(SearchInput.typed(query)), source: .typed)
  }

  public func forget(_ query: String) async {
    do throws(CoreError) {
      try await omnibox.forgetSearch(query)
      idle.recentSearches.removeAll { $0 == query }
      refreshIdleRows()
    } catch {
      return
    }
  }

  private func openScoped(_ scope: OmniboxScope, query: String) -> SearchOutcome {
    guard !query.isEmpty else { return .nothing }
    guard let target = scopedURL(scope, query: query) else { return .refused }
    return validate(target, source: .typed).map { .open($0, incognito: incognito) } ?? .refused
  }

  private func scopedURL(_ scope: OmniboxScope, query: String) -> String? {
    guard !SearchInput.isBlocked(query), let url = omnibox.scopedSearchURL(scope, query: query), !SearchInput.isBlocked(url) else { return nil }
    return url
  }

  private func scopedRows(_ scope: OmniboxScope) -> [SearchRow] {
    let typed = SearchInput.typed(text)
    guard !typed.isEmpty, let url = scopedURL(scope, query: typed) else { return [] }
    return [SearchRow(id: "scoped:" + typed, kind: .query(text: typed, url: url, bangEngine: scope.name, remembered: false))]
  }

  private func open(text: String, source: UrlSource) -> SearchOutcome {
    if SearchInput.isBlocked(text) { return .refused }
    let target: String
    switch omnibox.classify(text) {
    case .url(let url): target = url
    case .search: target = omnibox.resolve(text)
    }
    if SearchInput.isBlocked(target) { return .refused }
    return validate(target, source: source).map { .open($0, incognito: incognito) } ?? .refused
  }

  private func validate(_ url: String, source: UrlSource) -> ValidatedUrl? {
    guard !SearchInput.isBlocked(url), let validated = try? core.validateExternalUrl(url, source: source) else { return nil }
    if case .internal = validated.kind, !source.isTypedByPerson { return nil }
    guard !SearchInput.isBlocked(validated.url) else { return nil }
    return validated
  }

  private func refresh(preventInline: Bool) {
    work?.cancel()
    generation += 1
    let current = generation
    let query = text
    if let scope {
      completion = ""
      rows = scopedRows(scope)
      work = nil
      return
    }
    if trimmedText.isEmpty {
      completion = ""
      rows = idleRows()
      work = nil
      return
    }
    if let warm = omnibox.suggestWarm(query, options: options(preventInline: preventInline, remote: .none)) {
      publish(warm, query: query, generation: current)
      guard remoteText(for: query) != nil else {
        work = nil
        return
      }
      work = Task { [weak self] in
        try? await self?.fetchRemote(query: query, generation: current, preventInline: preventInline)
      }
      return
    }
    work = Task { [weak self] in
      await self?.run(query: query, generation: current, preventInline: preventInline)
    }
  }

  private func run(query: String, generation current: Int, preventInline: Bool) async {
    do {
      try await sleep(SearchTiming.localDebounce)
      let local = try await omnibox.suggest(query, options: options(preventInline: preventInline, remote: .none))
      guard current == generation, !Task.isCancelled else { return }
      publish(local, query: query, generation: current)
      try await fetchRemote(query: query, generation: current, preventInline: preventInline)
    } catch {
      return
    }
  }

  private func fetchRemote(query: String, generation current: Int, preventInline: Bool) async throws {
    guard let suggestable = remoteText(for: query), let request = omnibox.remoteRequest(suggestable), let url = URL(string: request) else { return }
    try await sleep(SearchTiming.remoteDebounce)
    guard current == generation, !incognito else { return }
    remoteFetches += 1
    let body: Data
    do {
      body = try await fetcher.fetch(url, limit: SearchTiming.longestRemoteBody, timeout: SearchTiming.remoteTimeout)
      omnibox.remoteAnswered(request, status: 200)
    } catch SuggestionFetchError.badStatus(let status) {
      omnibox.remoteAnswered(request, status: status)
      return
    }
    try Task.checkCancellation()
    guard body.count <= SearchTiming.longestRemoteBody, current == generation, !incognito else { return }
    let remote = omnibox.parseRemote(body)
    guard !remote.isEmpty else { return }
    let merged = try await omnibox.suggest(query, options: options(preventInline: preventInline || completion.isEmpty, remote: remote))
    guard current == generation, !Task.isCancelled, !incognito else { return }
    publish(merged, query: query, generation: current)
  }

  private func remoteText(for query: String) -> String? {
    guard !incognito, omnibox.remoteSuggestionsEnabled else { return nil }
    let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return nil }
    var isAddress = false
    if case .url = omnibox.classify(trimmed) { isAddress = true }
    return SearchInput.suggestable(trimmed, isAddress: isAddress)
  }

  private func options(preventInline: Bool, remote: OmniboxRemote) -> OmniboxSuggestOptions {
    OmniboxSuggestOptions(
      limit: UInt32(SearchTiming.typedLimit),
      nowMs: nowMs(),
      currentTabId: context.currentPage?.tabID,
      currentUrl: context.currentPage?.url,
      preventInline: preventInline,
      remote: remote
    )
  }

  private func publish(_ result: OmniboxResult, query: String, generation current: Int) {
    publishedGenerations.append(current)
    let typed = query.trimmingCharacters(in: .whitespaces)
    let blocked = SearchInput.isBlocked(typed)
    completion = blocked ? "" : result.completion
    let suggestActions = offersSearchActions(typed)
    rows = Self.typedRows(
      result.items,
      browseForMe: context.browseForMeAvailable && suggestActions ? typed : nil,
      settings: suggestActions && !blocked ? settingsSearch?.suggestions(for: typed) ?? [] : []
    )
    if let highlighted, !rows.indices.contains(highlighted) { self.highlighted = nil }
    reoffer()
  }

  static func typedRows(_ items: [OmniboxSuggestion], browseForMe: String?, settings: [SettingsSearchResult]) -> [SearchRow] {
    var built = items.compactMap(Self.row(for:))
    let limit = SearchTiming.typedLimit - (browseForMe == nil ? 0 : 1)
    let matches = settings.prefix(limit - min(1, built.count)).map { result in
      SearchRow(id: "settings:" + (result.page ?? ""), kind: .settings(result))
    }
    built.removeLast(max(0, built.count + matches.count - limit))
    if let typed = browseForMe {
      let row = SearchRow(id: "browseForMe", kind: .browseForMe(text: typed))
      let lowered = typed.lowercased()
      if let at = built.firstIndex(where: { $0.queryText?.lowercased() == lowered }) {
        built.insert(row, at: at + 1)
      } else {
        built.append(row)
      }
    }
    built.insert(contentsOf: matches, at: min(1, built.count))
    return built
  }

  private func offersSearchActions(_ typed: String) -> Bool {
    guard typed.count >= 3, !typed.hasPrefix("!"), !typed.contains(" !") else { return false }
    if case .url = omnibox.classify(typed) { return false }
    return true
  }

  static func row(for item: OmniboxSuggestion) -> SearchRow? {
    switch item {
    case .page(let key, let url, let title, _, let tabId):
      guard !SearchInput.isBlocked(url) else { return nil }
      return SearchRow(id: key, kind: .page(url: url, title: title, tabID: tabId))
    case .search(let key, let query, let url, let engine, _, let bang):
      return SearchRow(id: key, kind: .query(text: query, url: url, bangEngine: bang ? engine : nil, remembered: false))
    case .calc(let key, let expression, let value, _):
      return SearchRow(id: key, kind: .calculator(expression: expression, value: value))
    }
  }

  func idleRows() -> [SearchRow] {
    var lowest: [SearchRow] = []
    if let page = context.currentPage {
      lowest.append(SearchRow(id: "currentPage", kind: .currentPage(url: page.url, title: page.title)))
    }
    var idleRows: [SearchRow] = []
    if let pasteOffer { idleRows.append(SearchRow(id: "paste", kind: .paste(pasteOffer))) }
    if !incognito {
      idleRows += idle.recentSearches.map { SearchRow(id: "recent:" + $0, kind: .query(text: $0, url: "", bangEngine: nil, remembered: true)) }
      var shownURLs = Set<String>()
      for tab in idle.macTabs where shownURLs.insert(tab.url).inserted {
        idleRows.append(SearchRow(id: "mac:" + tab.url, kind: .macTab(url: tab.url, title: tab.title, device: tab.device)))
      }
    }
    return lowest + idleRows.prefix(SearchTiming.idleLimit)
  }
}

nonisolated public enum SearchScopeEntry {
  public static func keywordBySpace(typed: String, next: String) -> String? {
    guard !typed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, typed.last?.isWhitespace == false, next == typed + " " else { return nil }
    return typed
  }
}

nonisolated final class FallbackOmnibox: OmniboxServices {
  private let core: any CoreServices

  init(core: any CoreServices) {
    self.core = core
  }

  var remoteSuggestionsEnabled: Bool { false }

  func classify(_ text: String) -> OmniboxInput {
    if let validated = try? core.validateExternalUrl(text, source: .typed) { return .url(validated.url) }
    return .search(text)
  }

  func resolve(_ text: String) -> String {
    switch classify(text) {
    case .url(let url): return url
    case .search(let query):
      var components = URLComponents(string: "https://www.google.com/search")
      components?.queryItems = [URLQueryItem(name: "q", value: query)]
      return components?.string ?? "https://www.google.com/"
    }
  }

  func currentEngine() -> OmniboxEngine { OmniboxEngine(id: "google", name: "Google") }
  func remoteRequest(_ query: String) -> String? { nil }
  func remoteAnswered(_ request: String, status: Int) {}
  func parseRemote(_ body: Data) -> OmniboxRemote { .none }

  func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult {
    let trimmed = query.trimmingCharacters(in: .whitespaces)
    return OmniboxResult(items: [.search(key: "search:" + trimmed, query: trimmed, url: resolve(trimmed), engine: "Google", suggested: false, bang: false)])
  }

  func idle(limit: Int) async -> OmniboxIdle { .empty }
  func forgetSearch(_ query: String) async throws(CoreError) {}
}
