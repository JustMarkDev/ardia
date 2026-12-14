import ArdiaShell
import Testing
@testable import ArdiaBrowsing

@Suite struct MiniPlayerRulesTests {
  static func shows(media: String? = "a", isPrivate: Bool = false, selected: String? = "b", viewingPrivate: Bool = false, covered: Bool = false) -> Bool {
    MiniPlayerRules.shows(mediaTabID: media, mediaIsPrivate: isPrivate, selectedID: selected, viewingPrivate: viewingPrivate, covered: covered)
  }

  @Test func `the mini player shows for media playing in another tab`() {
    #expect(Self.shows())
  }

  @Test func `it stays out of the way on the page that is playing, like Expo`() {
    #expect(!Self.shows(selected: "a"))
  }

  @Test func `search or a sheet covers it, and it only shows on its own side of Incognito`() {
    #expect(!Self.shows(covered: true))
    #expect(!Self.shows(isPrivate: true))
    #expect(Self.shows(isPrivate: true, viewingPrivate: true))
    #expect(!Self.shows(media: nil))
  }

  @Test func `on the deck and Start it follows the side the user is on, not the last page`() {
    #expect(MiniPlayerRules.viewingPrivate(surface: .browsing, selectedIsPrivate: true, incognito: false))
    #expect(!MiniPlayerRules.viewingPrivate(surface: .deck, selectedIsPrivate: true, incognito: false))
    #expect(MiniPlayerRules.viewingPrivate(surface: .start, selectedIsPrivate: false, incognito: true))
    #expect(!MiniPlayerRules.viewingPrivate(surface: .browsing, selectedIsPrivate: nil, incognito: true))
  }

  @Test func `it shows on the deck and Start while another tab plays`() {
    for surface in [Surface.deck, .start] {
      let viewingPrivate = MiniPlayerRules.viewingPrivate(surface: surface, selectedIsPrivate: false, incognito: false)
      #expect(MiniPlayerRules.shows(mediaTabID: "a", mediaIsPrivate: false, selectedID: "b", viewingPrivate: viewingPrivate, covered: false))
      #expect(MiniPlayerRules.cardShows(dock: MiniPlayerDock.on(surface, browsing: MiniPlayerDock(fold: 1, hidden: true, dark: nil))))
    }
  }

  @Test func `the card hides with the bar and gives way to the beside form when the bar folds`() {
    #expect(MiniPlayerRules.cardShows(dock: .resting))
    #expect(!MiniPlayerRules.cardShows(dock: MiniPlayerDock(fold: 1, hidden: false, dark: nil)))
    #expect(!MiniPlayerRules.cardShows(dock: MiniPlayerDock(fold: 0, hidden: true, dark: nil)))
  }

  @Test func `media in another Space shows only with Show in Every Space on`() {
    let work = SpaceScope(current: "work", defaultId: "home", known: ["home", "work"])
    let elsewhere = CoreTab(id: "a", url: "https://a.example", title: "a", isPrivate: false, spaceId: "home", lastActiveMs: 1)
    let here = CoreTab(id: "b", url: "https://b.example", title: "b", isPrivate: false, spaceId: "work", lastActiveMs: 1)
    let secret = CoreTab(id: "c", url: "https://c.example", title: "c", isPrivate: true, spaceId: "home", lastActiveMs: 1)
    #expect(!MiniPlayerRules.admits(elsewhere, everySpace: false, scope: work))
    #expect(MiniPlayerRules.admits(elsewhere, everySpace: true, scope: work))
    #expect(MiniPlayerRules.admits(here, everySpace: false, scope: work))
    #expect(MiniPlayerRules.admits(secret, everySpace: false, scope: work))
    #expect(MiniPlayerRules.admits(elsewhere, everySpace: false, scope: .unsplit))
    #expect(!MiniPlayerRules.admits(nil, everySpace: true, scope: .unsplit))
  }
}
