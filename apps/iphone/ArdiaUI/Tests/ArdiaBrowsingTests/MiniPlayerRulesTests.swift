import ArdiaDesign
import ArdiaShell
import Testing
@testable import ArdiaBrowsing
@testable import ArdiaWeb

@Suite struct MiniPlayerRulesTests {
  static func shows(media: String? = "a", isPrivate: Bool = false, selected: String? = "b", viewingPrivate: Bool = false, covered: Bool = false) -> Bool {
    MiniPlayerRules.shows(mediaTabID: media, mediaIsPrivate: isPrivate, selectedID: selected, viewingPrivate: viewingPrivate, covered: covered)
  }

  @Test func `opening the deck leaves the playing page even when selection is unchanged`() {
    #expect(MiniPlayerRules.pageID(surface: .browsing, selectedID: "video") == "video")
    #expect(MiniPlayerRules.pageID(surface: .deck, selectedID: "video") == nil)
    #expect(MiniPlayerRules.pageID(surface: .start, selectedID: "video") == nil)
  }

  @Test func `both bottom player layouts are for audio only`() throws {
    let video = try #require(MediaReport.parse(["state": "playing", "video": true]))
    let audio = try #require(MediaReport.parse(["state": "playing", "video": false]))
    #expect(!MiniPlayerRules.usesAudioControls(video))
    #expect(MiniPlayerRules.usesAudioControls(audio))
  }

  #if canImport(UIKit)
  @Test func `a playing video cannot hide paused audio in another tab`() throws {
    let song = CoreTab(id: "song", url: "https://song.example", title: "Song", isPrivate: false, lastActiveMs: 1)
    let clip = CoreTab(id: "clip", url: "https://clip.example", title: "Clip", isPrivate: false, lastActiveMs: 2)
    let model = AppModel(core: PreviewCoreServices(tabs: [song, clip], selectedId: clip.id))
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let audio = session.tab(for: song)
    let video = session.tab(for: clip)
    let pausedAudio: MediaReport = try #require(MediaReport.parse(["state": "paused"]))
    let playingVideo: MediaReport = try #require(MediaReport.parse(["state": "playing", "video": true]))
    audio.state.media = pausedAudio
    video.state.media = playingVideo
    let source = MiniPlayerSource(model: model, preferences: MediaPreferences(autoPictureInPicture: false))
    #expect(source.audio(in: session)?.id == audio.id)
    audio.state.isMiniPlayerDismissed = true
    #expect(source.audio(in: session) == nil)
  }
  #endif

  @Test func `automatic video needs both preferences while manual pop out remains available`() throws {
    let video = try #require(MediaReport.parse(["state": "playing", "video": true, "canPip": true]))
    let audio = try #require(MediaReport.parse(["state": "playing", "video": false]))
    #expect(MiniPlayerRules.allowsAutomaticVideo(video, preferences: MediaPreferences()))
    #expect(!MiniPlayerRules.allowsAutomaticVideo(audio, preferences: MediaPreferences()))
    #expect(!MiniPlayerRules.allowsAutomaticVideo(video, preferences: MediaPreferences(miniPlayer: false)))
    #expect(!MiniPlayerRules.allowsAutomaticVideo(video, preferences: MediaPreferences(autoPictureInPicture: false)))
    #expect(video.canPopOut)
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
