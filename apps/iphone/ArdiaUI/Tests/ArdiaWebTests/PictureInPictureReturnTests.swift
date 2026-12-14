import Testing
@testable import ArdiaWeb

@Suite struct PictureInPictureReturnTests {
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
