import ArdiaShell
import ArdiaSystem
import Foundation

extension SystemIntegration {
  func spaces() -> [IntentSpace] {
    spaceHooks?.spaces() ?? []
  }

  func show(spaceID: String) throws(IntentFailure) {
    guard let id = IntentInput.spaceID(spaceID), let hooks = spaceHooks, hooks.spaces().contains(where: { $0.id == id }) else {
      throw .spaceGone
    }
    _ = hooks.select(id)
    model?.isIncognito = false
    hooks.showTabs()
  }

  func pageTarget(_ tab: TabEntity?) throws(IntentFailure) -> String {
    if let tab {
      guard let id = openTabIDs(for: [tab]).first else { throw .tabGone }
      return id
    }
    guard let selected = model?.selectedTab, selected.hasPage else { throw .noPage }
    guard !selected.isPrivate else { throw .privatePage }
    guard openTabEntity(id: selected.id) != nil else { throw .noPage }
    return selected.id
  }

  func bring(tabID: String) {
    guard let model else { return }
    model.isIncognito = false
    model.send(.dismissAll)
    if model.selectedTab?.id != tabID { model.selectTab(id: tabID) }
  }

  func load(_ url: URL, inTab tab: TabEntity) throws(IntentFailure) {
    let page = try validated(url)
    guard let model, !model.shell.isOnboarding else {
      router.route(.open(url: page.url))
      return
    }
    guard let id = openTabIDs(for: [tab]).first else { throw .tabGone }
    bring(tabID: id)
    model.loadInSelectedTab(page)
  }

  func find(_ phrase: String, in tab: TabEntity?) async throws(IntentFailure) {
    guard let clean = IntentInput.findPhrase(phrase) else { throw .emptyPhrase }
    let id = try pageTarget(tab)
    bring(tabID: id)
    guard await findOnPage?(id, clean) == true else { throw .pageNotLoaded }
  }

  func bookmark(url: String, name: String?) async throws(IntentFailure) -> BookmarkEntity? {
    let page = try validated(text: url)
    let title = IntentInput.bookmarkName(name) ?? WebLink.host(of: page.url) ?? page.url
    switch await saveBookmark?(page.url, title) ?? .failed {
    case .needsSync: throw .needsSync
    case .failed: throw .bookmarkNotSaved
    case .saved: break
    }
    bookmarksChanged()
    guard let saved = await bookmarks().first(where: { $0.url == page.url }) else { return nil }
    return await entities([saved]).first
  }

  func bookmark(tab: TabEntity, name: String?) async throws(IntentFailure) -> BookmarkEntity? {
    guard let id = openTabIDs(for: [tab]).first, let open = openTabs().first(where: { $0.id == id }) else { throw .tabGone }
    return try await bookmark(url: open.url, name: name ?? open.displayTitle)
  }

  func clear(_ span: HistorySpan) async throws(IntentFailure) {
    guard await clearHistory?(span) == true else { throw .historyNotCleared }
  }
}
