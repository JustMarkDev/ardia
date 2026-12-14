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
}
