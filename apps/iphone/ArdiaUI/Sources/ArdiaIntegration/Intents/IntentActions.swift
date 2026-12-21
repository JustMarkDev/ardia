import ArdiaShell
import ArdiaSystem
import Foundation

extension SystemIntegration {
  func validated(_ url: URL) throws(IntentFailure) -> ValidatedUrl {
    let clean = try IntentInput.webURL(url)
    return try validated(text: clean)
  }

  func validated(text: String) throws(IntentFailure) -> ValidatedUrl {
    guard let model, let checked = try? model.core.validateExternalUrl(text, source: .intent), checked.kind == .web else {
      throw .notWebPage
    }
    return checked
  }

  func createTab(url: URL?, isPrivate: Bool) throws(IntentFailure) -> TabEntity? {
    guard let url else {
      router.route(isPrivate ? .incognito : .search(query: nil))
      return nil
    }
    let page = try validated(url)
    guard let model, !model.shell.isOnboarding else {
      router.route(isPrivate ? .incognito : .open(url: page.url))
      return nil
    }
    model.isIncognito = isPrivate
    model.send(.dismissAll)
    model.openPage(page, isPrivate: isPrivate)
    guard !isPrivate, let opened = model.selectedTab, !opened.isPrivate, opened.url == page.url else { return nil }
    return openTabEntity(id: opened.id)
  }

  func openTabs() -> [IntentTab] {
    guard let model else { return [] }
    return IntentRouter.intentTabs(model.tabs).filter { LinkRules.isCleanID($0.id) && WebLink.clean($0.url) != nil }
  }

  func openTabEntity(id: String) -> TabEntity? {
    guard let clean = IntentInput.tabID(id), let tab = openTabs().first(where: { $0.id.lowercased() == clean }) else { return nil }
    return TabEntity(tab, icon: icons.cachedIcon(for: tab.url))
  }

  func openTabIDs(for entities: [TabEntity]) -> [String] {
    let open = Dictionary(openTabs().map { ($0.id.lowercased(), $0.id) }, uniquingKeysWith: { first, _ in first })
    var seen = Set<String>()
    return entities.compactMap { IntentInput.tabID($0.id) }.compactMap { open[$0] }.filter { seen.insert($0).inserted }
  }

  func closeTabs(ids: [String]) -> Int {
    guard let model else { return 0 }
    var open = Set(openTabs().map(\.id))
    let closing = ids.filter { open.remove($0) != nil }
    for id in closing { model.closeTab(id: id) }
    return closing.count
  }

  func open(bookmarkID: String, inTab tab: TabEntity?) async throws(IntentFailure) {
    guard let id = IntentInput.bookmarkID(bookmarkID),
      let bookmark = await bookmarks().first(where: { $0.id == id })
    else { throw .bookmarkGone }
    let page = try validated(text: bookmark.url)
    guard let model, !model.shell.isOnboarding else {
      router.route(.open(url: page.url))
      return
    }
    model.isIncognito = false
    model.send(.dismissAll)
    if let tab, let tabID = openTabIDs(for: [tab]).first {
      model.selectTab(id: tabID)
      model.loadInSelectedTab(page)
    } else {
      model.openPage(page)
    }
  }

  func summaryTarget(_ tab: TabEntity?) throws(IntentFailure) -> TabEntity {
    if let tab {
      guard let id = openTabIDs(for: [tab]).first, let entity = openTabEntity(id: id) else { throw .tabGone }
      return entity
    }
    guard let selected = model?.selectedTab, selected.hasPage else { throw .noPage }
    guard !selected.isPrivate else { throw .privatePage }
    guard let entity = openTabEntity(id: selected.id) else { throw .noPage }
    return entity
  }
}
