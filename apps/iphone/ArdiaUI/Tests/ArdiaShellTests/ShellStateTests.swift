import ArdiaDesign
import Foundation
import Testing
@testable import ArdiaShell

struct ShellStateTests {
  @Test func `starts on start, shows a tab, opens and closes the deck`() {
    var state = ShellState()
    #expect(state.surface == .start)
    state.handle(.showSelectedTab(hasPage: true))
    #expect(state.surface == .browsing)
    state.handle(.openDeck)
    #expect(state.surface == .deck)
    state.handle(.closeDeck(selectedHasPage: false))
    #expect(state.surface == .start)
  }

  @Test func `closing the deck only acts from the deck`() {
    var state = ShellState(surface: .browsing)
    state.handle(.closeDeck(selectedHasPage: false))
    #expect(state.surface == .browsing)
  }

  @Test func `a tab with no page shows the start page`() {
    var state = ShellState(surface: .deck)
    state.handle(.showSelectedTab(hasPage: false))
    #expect(state.surface == .start)
  }

  @Test func `losing the selected page returns browsing to start but leaves the deck`() {
    var browsing = ShellState(surface: .browsing)
    browsing.handle(.tabsChanged(selectedHasPage: false))
    #expect(browsing.surface == .start)
    var deck = ShellState(surface: .deck)
    deck.handle(.tabsChanged(selectedHasPage: false))
    #expect(deck.surface == .deck)
  }

  @Test func `search overlays any surface and closes when the deck opens`() {
    var state = ShellState(surface: .browsing)
    state.handle(.openSearch(SearchSession(anchor: .address)))
    #expect(state.search?.anchor == .address)
    #expect(state.surface == .browsing)
    state.handle(.openDeck)
    #expect(state.search == nil)
  }

  @Test func `committing a search browses`() {
    var state = ShellState()
    state.handle(.openSearch(SearchSession(anchor: .startPlus)))
    state.handle(.searchCommitted)
    #expect(state.search == nil)
    #expect(state.surface == .browsing)
  }

  @Test func `opening search dismisses sheets and covers`() {
    var state = ShellState()
    state.handle(.present(.settings(page: nil)))
    state.handle(.openSearch(SearchSession(anchor: nil)))
    #expect(state.sheet == nil)
    #expect(state.pending == nil)
  }

  @Test func `only one sheet at a time: the next waits for the dismissal`() {
    var state = ShellState(surface: .browsing)
    state.handle(.present(.pageMenu))
    #expect(state.sheet == .pageMenu)
    state.handle(.present(.share(url: "https://ardia.dev/")))
    #expect(state.sheet == nil)
    state.handle(.present(.share(url: "https://ardia.dev/")))
    #expect(state.sheet == nil)
    #expect(state.pending == .sheet(.share(url: "https://ardia.dev/")))
    state.handle(.sheetDismissed)
    #expect(state.sheet == .share(url: "https://ardia.dev/"))
    #expect(state.pending == nil)
  }

  @Test func `a cover from the page menu waits for the menu to go`() {
    var state = ShellState(surface: .browsing)
    state.handle(.present(.pageMenu))
    state.handle(.presentCover(.reader))
    #expect(state.sheet == nil)
    #expect(state.cover == nil)
    state.handle(.sheetDismissed)
    #expect(state.cover == .reader)
    state.handle(.dismissCover)
    state.handle(.coverDismissed)
    #expect(!state.isPresenting)
  }

  @Test func `presenting the same sheet twice is a no-op`() {
    var state = ShellState()
    state.handle(.present(.archive))
    state.handle(.present(.archive))
    #expect(state.sheet == .archive)
    #expect(state.pending == nil)
  }

  @Test func `a stray dismissal does not promote anything`() {
    var state = ShellState()
    state.handle(.sheetDismissed)
    state.handle(.coverDismissed)
    #expect(!state.isPresenting)
  }

  @Test func `onboarding covers everything and ends`() {
    var state = ShellState()
    state.handle(.openSearch(SearchSession(anchor: nil)))
    state.handle(.beginOnboarding)
    #expect(state.isOnboarding)
    #expect(state.search == nil)
    state.handle(.finishOnboarding)
    #expect(!state.isOnboarding)
  }

  @Test(arguments: [SheetRoute.pageMenu, .passwordsPicker, .share(url: "x")])
  func `transient sheets are not restored`(route: SheetRoute) {
    #expect(!route.isRestorable)
    #expect(ShellRestoration(surface: .start, sheet: route, onboardingStep: nil).sheet == nil)
  }

  @Test func `presenting site settings from page menu hands off cleanly`() {
    var state = ShellState(surface: .browsing)
    state.handle(.present(.pageMenu))
    #expect(state.sheet == .pageMenu)

    state.handle(.present(.settings(page: "siteSettings")))
    #expect(state.sheet == nil)

    state.handle(.sheetDismissed)
    #expect(state.sheet == .settings(page: "siteSettings"))
  }

  @Test func `restoration round trips and rejects junk`() throws {
    let restoration = ShellRestoration(surface: .deck, sheet: .library(.history), onboardingStep: 99)
    #expect(restoration.onboardingStep == 32)
    let data = try #require(restoration.encoded())
    #expect(ShellRestoration.decode(data) == restoration)
    #expect(ShellRestoration.decode(Data("nonsense".utf8)) == nil)
    #expect(ShellRestoration.decode(nil) == nil)
    #expect(ShellRestoration.decode(Data(count: ShellRestoration.largestEncoding + 1)) == nil)
    let future = Data(#"{"version":2,"surface":"deck"}"#.utf8)
    #expect(ShellRestoration.decode(future) == nil)
  }

  @Test func `launch options parse only known values`() {
    let options = LaunchOptions(arguments: ["Ardia", "-ArdiaDemo", "YES", "-ArdiaToast", "copied", "-ArdiaSurface", "deck", "-ArdiaOpenSheet", "history", "-ArdiaColorScheme", "dark", "-Flag"])
    #expect(options.demo)
    #expect(options.toast == "copied")
    #expect(options.surface == .deck)
    #expect(options.sheet == .library(.history))
    #expect(options.scheme == .dark)
    #expect(LaunchOptions(arguments: ["-ArdiaSurface", "nowhere"]).surface == nil)
    #expect(LaunchOptions(arguments: ["-ArdiaToast", String(repeating: "x", count: 40)]).toast == nil)
    #expect(LaunchOptions(arguments: ["-ArdiaToast"]).toast == nil)
  }
}
