import ArdiaShell
import Testing
@testable import ArdiaWeb

@Suite struct PictureInPictureReturnTests {
  @Test func `returning to the selected video tab leaves the deck without selecting it again`() {
    let model = AppModel.preview(surface: .browsing)
    let revision = model.tabs.revision
    model.send(.openDeck)
    model.returnFromPictureInPicture(to: "demo-1")
    #expect(model.shell.surface == .browsing)
    #expect(model.tabs.revision == revision)
  }

  @Test func `returning to the selected video tab while browsing still reveals its page`() {
    let model = AppModel.preview(surface: .browsing)
    let reveals = model.pageReveals
    model.returnFromPictureInPicture(to: "demo-1")
    #expect(model.shell.surface == .browsing)
    #expect(model.pageReveals == reveals + 1)
    model.closeTab(id: "demo-1")
    model.returnFromPictureInPicture(to: "demo-1")
    #expect(model.pageReveals == reveals + 1)
  }

  @Test func `return follows the playing tab's mode and ignores a tab that has since closed`() {
    let video = CoreTab(id: "video", url: "https://video.example/", title: "", isPrivate: true, lastActiveMs: 1)
    let model = AppModel(core: PreviewCoreServices(tabs: [video]))
    model.returnFromPictureInPicture(to: video.id)
    #expect(model.selectedTab?.id == video.id)
    #expect(model.isIncognito)
    model.closeTab(id: video.id)
    model.send(.openDeck)
    model.returnFromPictureInPicture(to: video.id)
    #expect(model.shell.surface == .deck)
    #expect(model.selectedTab == nil)
  }

  @Test func `returning from Picture in Picture in the app goes to its tab at once`() {
    var tracker = PictureInPictureReturn()
    #expect(tracker.ended("a", stillPlaying: true, at: 10) == "a")
  }

  @Test func `closing the floating window leaves the current tab alone`() {
    var tracker = PictureInPictureReturn()
    #expect(tracker.ended("a", stillPlaying: false, at: 10) == nil)
    tracker.resignedActive()
    #expect(tracker.ended("a", stillPlaying: false, at: 11) == nil)
    #expect(tracker.becameActive(at: 11.2) == nil)
  }

  @Test func `the floating window's return button opens Ardia on its tab when Ardia comes back soon after`() {
    var tracker = PictureInPictureReturn()
    tracker.resignedActive()
    #expect(tracker.ended("a", stillPlaying: true, at: 10) == nil)
    #expect(tracker.becameActive(at: 10 + PictureInPictureReturn.window) == "a")
    #expect(tracker.becameActive(at: 11) == nil)
  }

  @Test func `coming back long after the window ended stays where you were`() {
    var tracker = PictureInPictureReturn()
    tracker.resignedActive()
    _ = tracker.ended("a", stillPlaying: true, at: 10)
    #expect(tracker.becameActive(at: 10 + PictureInPictureReturn.window + 0.1) == nil)
  }
}
