import Testing
@testable import ArdiaWeb

@Suite struct MediaDepartureTests {
  @Test func `only one automatic request owns each video departure`() throws {
    var video = try #require(MediaReport.parse(["state": "playing", "video": true]))
    var departure = VideoDeparture.attached
    let first = departure.request(for: video)
    let repeated = departure.request(for: video)
    #expect(first != nil && repeated == nil && departure.requestID == first)
    departure = .inline
    #expect(!departure.isAway && departure.requestID == nil)
    departure = .attached
    video.inPictureInPicture = true
    let alreadyFloating = departure.request(for: video)
    video.inPictureInPicture = false
    let next = departure.request(for: video)
    #expect(alreadyFloating == nil && next != nil && next != first)
  }

  @Test func `with Keep Playing on, leaving pauses nothing and checks nothing later`() {
    var departure = MediaDeparture()
    let left = departure.left(keepsPlaying: true, pictureInPictureSupported: true)
    #expect(left == nil)
    #expect(departure.afterGrace(1, keepsPlaying: true) == nil)
  }

  @Test func `with Keep Playing off, a full-screen video is spared so WebKit can float it, then checked after the grace`() throws {
    var departure = MediaDeparture()
    let left = departure.left(keepsPlaying: false, pictureInPictureSupported: true)
    let leaving = try #require(left)
    #expect(leaving.now == .pauseUnlessFloatingOrFullScreen)
    let departed = try #require(leaving.checkAfterGrace)
    #expect(departure.afterGrace(departed, keepsPlaying: false) == .pauseUnlessFloating)
  }

  @Test func `without Picture in Picture on the device, leaving pauses everything at once`() {
    var departure = MediaDeparture()
    let left = departure.left(keepsPlaying: false, pictureInPictureSupported: false)
    #expect(left == MediaDeparture.Leaving(now: .pauseUnlessFloating, checkAfterGrace: nil))
  }

  @Test func `coming back before the grace ends cancels the later pause`() throws {
    var departure = MediaDeparture()
    let left = departure.left(keepsPlaying: false, pictureInPictureSupported: true)
    let departed = try #require(left?.checkAfterGrace)
    departure.returned()
    #expect(departure.afterGrace(departed, keepsPlaying: false) == nil)
  }

  @Test func `only the latest trip away gets its later pause`() throws {
    var departure = MediaDeparture()
    let firstLeft = departure.left(keepsPlaying: false, pictureInPictureSupported: true)
    let first = try #require(firstLeft?.checkAfterGrace)
    departure.returned()
    let secondLeft = departure.left(keepsPlaying: false, pictureInPictureSupported: true)
    let second = try #require(secondLeft?.checkAfterGrace)
    #expect(departure.afterGrace(first, keepsPlaying: false) == nil)
    #expect(departure.afterGrace(second, keepsPlaying: false) == .pauseUnlessFloating)
  }

  @Test func `turning Keep Playing on during the grace keeps the video playing`() throws {
    var departure = MediaDeparture()
    let left = departure.left(keepsPlaying: false, pictureInPictureSupported: true)
    let departed = try #require(left?.checkAfterGrace)
    #expect(departure.afterGrace(departed, keepsPlaying: true) == nil)
  }
}
