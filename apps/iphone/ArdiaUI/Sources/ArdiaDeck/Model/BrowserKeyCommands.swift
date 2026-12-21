import ArdiaDesign
import ArdiaShell
import Foundation

public struct BrowserKeyCommands {
  public let deck: DeckModel

  public init(controller: DeckController) {
    deck = controller.deck
  }

  init(deck: DeckModel) {
    self.deck = deck
  }

  private var app: AppModel { deck.app }

  private var isReady: Bool {
    !app.shell.isOnboarding && !app.shell.isPresenting && app.shell.search == nil
  }

  private var page: PageInfo? {
    guard isReady, app.shell.surface == .browsing, app.selectedTab?.hasPage == true else { return nil }
    return app.pageCommands?.pageInfo
  }

  private var side: DeckSide {
    (app.selectedTab?.isPrivate ?? app.isIncognito) ? .incognito : .normal
  }

  private var shownTabs: [DeckTab] {
    deck.source.snapshot.tabs(on: side)
  }

  private var closingID: String? {
    guard isReady else { return nil }
    return app.shell.surface == .deck ? deck.focusedTab?.id : app.selectedTab?.id
  }

  public func isEnabled(_ command: BrowserKeyCommand) -> Bool {
    switch command {
    case .newTab, .newIncognitoTab, .openLocation, .showAllTabs: isReady
    case .closeTab: closingID != nil
    case .reopenClosedTab: isReady && deck.source.snapshot.canReopen
    case .reload: page != nil
    case .find: page?.canFind == true
    case .back: page?.canGoBack == true
    case .forward: page?.canGoForward == true
    case .showTab(let number): isReady && tab(number: number) != nil
    }
  }

  public func perform(_ command: BrowserKeyCommand) {
    guard isEnabled(command) else { return }
    switch command {
    case .newTab: openSearch(incognito: false)
    case .newIncognitoTab: openSearch(incognito: true)
    case .openLocation: openLocation()
    case .closeTab: if let id = closingID { deck.close(id) }
    case .reopenClosedTab: reopen()
    case .reload: app.pageCommands?.reload()
    case .find: app.pageCommands?.find()
    case .back: app.pageCommands?.goBack()
    case .forward: app.pageCommands?.goForward()
    case .showTab(let number): if let tab = tab(number: number) { deck.open(tab) }
    case .showAllTabs: toggleDeck()
    }
  }

  func tab(number: Int) -> DeckTab? {
    let tabs = shownTabs
    guard number >= 1 else { return nil }
    return number >= 9 ? tabs.last : tabs.indices.contains(number - 1) ? tabs[number - 1] : nil
  }

  private var plusAnchor: SearchAnchorID? {
    let anchor: SearchAnchorID =
      switch app.shell.surface {
      case .start: .startPlus
      case .browsing: .address
      case .deck: .deckPlus
      }
    return app.searchAnchors[anchor] == nil ? nil : anchor
  }

  private func openSearch(incognito: Bool) {
    app.isIncognito = incognito
    app.send(.openSearch(SearchSession(anchor: plusAnchor, incognito: incognito)))
  }

  private func openLocation() {
    guard app.shell.surface == .browsing, let tab = app.selectedTab, tab.hasPage else {
      openSearch(incognito: app.isIncognito)
      return
    }
    let anchor: SearchAnchorID? = app.searchAnchors[.address] == nil ? nil : .address
    app.send(.openSearch(SearchSession(anchor: anchor, query: tab.url, incognito: tab.isPrivate)))
  }

  private func reopen() {
    let before = Set(deck.source.snapshot.tabs.map(\.id))
    guard deck.source.perform(.reopenLastClosed) else { return }
    deck.refresh()
    let after = deck.source.snapshot
    let restored = after.tabs.filter { !before.contains($0.id) }
    guard
      let fresh = restored.first(where: { $0.id == after.selectedId })
        ?? restored.first(where: { !$0.isPrivate && $0.spaceId == after.currentSpace?.id })
        ?? restored.first
    else { return }
    app.isIncognito = false
    deck.open(fresh)
  }

  private func toggleDeck() {
    if app.shell.surface == .deck {
      app.send(.closeDeck(selectedHasPage: app.selectedTab?.hasPage == true))
    } else {
      app.send(.openDeck)
    }
  }
}
