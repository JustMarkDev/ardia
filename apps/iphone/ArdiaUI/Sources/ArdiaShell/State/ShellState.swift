import ArdiaDesign
import Foundation

nonisolated public enum ShellEvent: Hashable, Sendable {
  case tabsChanged(selectedHasPage: Bool)
  case showSelectedTab(hasPage: Bool)
  case openDeck
  case closeDeck(selectedHasPage: Bool)
  case openSearch(SearchSession)
  case closeSearch
  case searchCommitted
  case present(SheetRoute)
  case dismissSheet
  case sheetDismissed
  case presentCover(CoverRoute)
  case dismissCover
  case coverDismissed
  case dismissAll
  case beginOnboarding
  case finishOnboarding
}

nonisolated public struct ShellState: Hashable, Sendable {
  public private(set) var surface: Surface
  public private(set) var search: SearchSession?
  public private(set) var sheet: SheetRoute?
  public private(set) var cover: CoverRoute?
  public private(set) var pending: Presentation?
  public private(set) var isOnboarding: Bool

  public enum Presentation: Hashable, Sendable {
    case sheet(SheetRoute)
    case cover(CoverRoute)
  }

  public init(surface: Surface = .start, sheet: SheetRoute? = nil, isOnboarding: Bool = false) {
    self.surface = surface
    self.sheet = sheet
    self.isOnboarding = isOnboarding
  }

  public var isPresenting: Bool { sheet != nil || cover != nil }

  public mutating func handle(_ event: ShellEvent) {
    switch event {
    case .tabsChanged(let selectedHasPage):
      if surface == .browsing, !selectedHasPage { surface = .start }
    case .showSelectedTab(let hasPage):
      search = nil
      surface = hasPage ? .browsing : .start
    case .openDeck:
      search = nil
      surface = .deck
    case .closeDeck(let selectedHasPage):
      guard surface == .deck else { return }
      surface = selectedHasPage ? .browsing : .start
    case .openSearch(let session):
      sheet = nil
      cover = nil
      pending = nil
      search = session
    case .closeSearch:
      search = nil
    case .searchCommitted:
      search = nil
      surface = .browsing
    case .present(let route):
      present(.sheet(route))
    case .dismissSheet:
      sheet = nil
    case .sheetDismissed:
      if sheet == nil { promotePending() }
    case .presentCover(let route):
      present(.cover(route))
    case .dismissCover:
      cover = nil
    case .coverDismissed:
      if cover == nil { promotePending() }
    case .dismissAll:
      search = nil
      sheet = nil
      cover = nil
      pending = nil
    case .beginOnboarding:
      isOnboarding = true
      search = nil
    case .finishOnboarding:
      isOnboarding = false
    }
  }

  private mutating func present(_ presentation: Presentation) {
    if presentation == current { return }
    guard isPresenting || pending != nil else {
      show(presentation)
      return
    }
    pending = presentation
    sheet = nil
    cover = nil
  }

  private var current: Presentation? {
    if let sheet { return .sheet(sheet) }
    if let cover { return .cover(cover) }
    return nil
  }

  private mutating func show(_ presentation: Presentation) {
    switch presentation {
    case .sheet(let route): sheet = route
    case .cover(let route): cover = route
    }
  }

  private mutating func promotePending() {
    guard let next = pending, !isPresenting else { return }
    pending = nil
    show(next)
  }
}
