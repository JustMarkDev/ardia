import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct DownloadIndicatorTests {
  @Test func `the ring waits 800 ms before it shows`() {
    let running = [RunningDownload(startedAt: 10, received: 50, expected: 100)]
    #expect(DownloadIndicatorRules.state(running: running, unseenFailures: 0, lastFinishedAt: nil, now: 10.5) == .none)
    #expect(DownloadIndicatorRules.state(running: running, unseenFailures: 0, lastFinishedAt: nil, now: 10.8) == .ring(progress: 0.5))
    #expect(DownloadIndicatorRules.nextChange(running: running, lastFinishedAt: nil, now: 10.5) == 10.8)
  }

  @Test func `progress is indeterminate when any size is unknown`() {
    let running = [RunningDownload(startedAt: 0, received: 50, expected: 100), RunningDownload(startedAt: 0, received: 5, expected: nil)]
    #expect(DownloadIndicatorRules.state(running: running, unseenFailures: 0, lastFinishedAt: nil, now: 5) == .ring(progress: nil))
    let overshoot = [RunningDownload(startedAt: 0, received: 500, expected: 100)]
    #expect(DownloadIndicatorRules.progress(of: overshoot) == 1)
  }

  @Test func `failures warn until seen and the check holds for 1.5 seconds`() {
    #expect(DownloadIndicatorRules.state(running: [], unseenFailures: 2, lastFinishedAt: 9, now: 9.2) == .warning(failures: 2))
    #expect(DownloadIndicatorRules.state(running: [], unseenFailures: 0, lastFinishedAt: 9, now: 10.4) == .done)
    #expect(DownloadIndicatorRules.state(running: [], unseenFailures: 0, lastFinishedAt: 9, now: 10.5) == .none)
    #expect(DownloadIndicatorRules.nextChange(running: [], lastFinishedAt: 9, now: 10) == 10.5)
  }

  @Test func `spoken values floor progress to tens and count failures`() {
    #expect(DownloadIndicatorRules.value(for: .ring(progress: 0.47), running: 2) == "2 in progress, 40%")
    #expect(DownloadIndicatorRules.value(for: .ring(progress: nil), running: 1) == "1 in progress")
    #expect(DownloadIndicatorRules.value(for: .warning(failures: 1), running: 0) == "1 failed")
    #expect(DownloadIndicatorRules.value(for: .warning(failures: 3), running: 0) == "3 failed")
    #expect(DownloadIndicatorRules.value(for: .done, running: 0) == "Finished")
  }

  @Test(arguments: [
    (NSURLErrorDomain, NSURLErrorHTTPTooManyRedirects, DownloadFailureReason.tooManyRedirects),
    (NSURLErrorDomain, NSURLErrorNotConnectedToInternet, .network),
    (NSURLErrorDomain, NSURLErrorZeroByteResource, .noFile),
    (NSURLErrorDomain, NSURLErrorCannotWriteToFile, .cannotWrite),
    (NSURLErrorDomain, NSURLErrorCancelled, .cancelled),
    (NSCocoaErrorDomain, NSFileWriteOutOfSpaceError, .outOfSpace),
    (NSPOSIXErrorDomain, Int(ENOSPC), .outOfSpace),
  ])
  func `download errors map to the spec's reasons`(domain: String, code: Int, reason: DownloadFailureReason) {
    #expect(DownloadFailureReason.from(domain: domain, code: code) == reason)
  }
}

@Suite struct MediaReportTests {
  @Test func `manual pop out requires a supported playing inline video`() throws {
    func canPopOut(state: String = "playing", video: Bool = true, supported: Bool = true, floating: Bool = false) throws -> Bool {
      let report = try #require(MediaReport.parse(["state": state, "video": video, "canPip": supported, "pip": floating]))
      return report.canPopOut
    }
    #expect(try canPopOut())
    #expect(try !canPopOut(state: "paused"))
    #expect(try !canPopOut(video: false))
    #expect(try !canPopOut(supported: false))
    #expect(try !canPopOut(floating: true))
  }

  @Test func `a well formed report parses`() throws {
    let report = try #require(MediaReport.parse(["state": "playing", "title": "Song", "artist": "A", "duration": 200.0, "position": 12.5, "rate": 1.0, "video": true]))
    #expect(report.state == .playing)
    #expect(report.title == "Song")
    #expect(report.duration == 200)
    #expect(report.position == 12.5)
    #expect(report.isVideo)
  }

  @Test func `a pause never brings back a closed player but play does`() throws {
    let playing = try #require(MediaReport.parse(["state": "playing", "title": "Song"]))
    let paused = try #require(MediaReport.parse(["state": "paused", "title": "Song"]))
    let ended = try #require(MediaReport.parse(["state": "ended", "title": "Song"]))
    #expect(MediaReport.shown(paused, replacing: nil) == nil)
    #expect(MediaReport.shown(paused, replacing: playing) == paused)
    #expect(MediaReport.shown(playing, replacing: nil) == playing)
    #expect(MediaReport.shown(ended, replacing: playing) == nil)
  }

  @Test func `a paused video floating in Picture in Picture keeps its player and reports that it floats`() throws {
    let floating = try #require(MediaReport.parse(["state": "paused", "title": "Clip", "video": true, "pip": true]))
    #expect(floating.inPictureInPicture)
    #expect(MediaReport.shown(floating, replacing: nil) == floating)
    var inline = floating
    inline.inPictureInPicture = false
    #expect(MediaReport.change(from: floating, to: inline, elapsed: 0) == .presentation)
    #expect(try #require(MediaReport.parse(["state": "playing", "pip": 1])).inPictureInPicture == false)
  }

  @Test func `the Picture in Picture command aims only at videos and toggles`() {
    #expect(MediaCommand.pictureInPicture.needsVideo)
    #expect(!MediaCommand.pause.needsVideo)
    #expect(PageScripts.mediaCommand(.pictureInPicture, skipSeconds: 15).contains("if (floating(element)) { leave(); } else { enter(); }"))
  }

  @Test func `hostile values are rejected or clamped`() throws {
    #expect(MediaReport.parse("playing") == nil)
    #expect(MediaReport.parse(["state": "exploding"]) == nil)
    #expect(MediaReport.parse(Dictionary(uniqueKeysWithValues: (0..<40).map { ("k\($0)", $0) })) == nil)
    let report = try #require(MediaReport.parse([
      "state": "paused", "title": String(repeating: "t", count: 5000) + "\u{202E}", "duration": Double.infinity, "position": -4.0, "rate": 99.0, "artist": 7,
    ]))
    #expect(report.title.count == MediaReport.longestText)
    #expect(report.duration == nil)
    #expect(report.position == 0)
    #expect(report.rate == 16)
    #expect(report.artist.isEmpty)
  }

  @Test func `a boolean is not read as a number`() throws {
    let report = try #require(MediaReport.parse(["state": "playing", "duration": true]))
    #expect(report.duration == nil)
  }

  @Test func `only a change a person can see counts, and the playhead counts only when it jumps`() throws {
    let playing = MediaReport(state: .playing, title: "Song", artist: "A", duration: 200, position: 10, rate: 1, isVideo: false)
    var later = playing
    later.position = 14
    #expect(MediaReport.change(from: playing, to: later, elapsed: 4) == .none)
    #expect(MediaReport.change(from: playing, to: later, elapsed: 0.5) == .seek)
    var paused = later
    paused.state = .paused
    #expect(MediaReport.change(from: playing, to: paused, elapsed: 4) == .presentation)
    var stillPaused = paused
    stillPaused.position = 14
    #expect(MediaReport.change(from: paused, to: stillPaused, elapsed: 30) == .none)
    var retitled = later
    retitled.title = "Next"
    #expect(MediaReport.change(from: playing, to: retitled, elapsed: 4) == .presentation)
    #expect(MediaReport.change(from: nil, to: playing, elapsed: 0) == .presentation)
    #expect(MediaReport.change(from: playing, to: nil, elapsed: 0) == .presentation)
    #expect(MediaReport.change(from: nil, to: nil, elapsed: 0) == .none)
  }

  @Test func `media commands clamp the skip length and run only in the isolated world`() {
    #expect(PageScripts.mediaCommand(.skipBack, skipSeconds: 1000).contains("- 120"))
    #expect(PageScripts.mediaCommand(.skipForward, skipSeconds: .nan).contains("+ 15"))
    #expect(PageScripts.mediaWorldName == "ArdiaMedia")
    #expect(PageScripts.mediaReporter.contains("messageHandlers.ardiaMedia"))
  }
}

@Suite struct StorageTests {
  @Test func `tab file names accept only safe identifiers`() {
    #expect(TabFileName.make("demo-1", extension: "jpg") == "demo-1.jpg")
    #expect(TabFileName.make("../escape", extension: "jpg") == nil)
    #expect(TabFileName.make("a/b", extension: "jpg") == nil)
    #expect(TabFileName.make("", extension: "jpg") == nil)
    #expect(TabFileName.make(String(repeating: "a", count: 200), extension: "jpg") == nil)
  }

  @Test func `session state round trips through the disk, refuses oversized blobs and prunes closed tabs`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: "ardia-web-tests-" + UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SessionStateStore(directory: directory)
    store.save(Data([1, 2, 3]), for: "a")
    store.save(Data([4]), for: "b")
    store.save(Data([5]), for: "../c")
    #expect(await store.load("a") == Data([1, 2, 3]))
    store.save(Data(count: SessionStateStore.longest + 1), for: "a")
    await store.flushed()
    let reopened = SessionStateStore(directory: directory)
    #expect(await reopened.load("a") == Data([1, 2, 3]))
    #expect(await reopened.load("b") == Data([4]))
    store.prune(keeping: ["a"])
    await store.flushed()
    #expect(await reopened.load("b") == nil)
    #expect(await reopened.load("a") != nil)
    store.remove("a")
    #expect(await store.load("a") == nil)
    await store.flushed()
    #expect(await reopened.load("a") == nil)
  }

  @Test func `a burst of saves for one tab lands as the last one, and a later close wins over an earlier save`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: "ardia-web-tests-" + UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SessionStateStore(directory: directory)
    for step in 0..<200 {
      store.save(Data([UInt8(step % 256), 7]), for: "a")
      store.save(Data([UInt8(step % 256)]), for: "closed")
      #expect(await store.load("a") == Data([UInt8(step % 256), 7]))
    }
    store.remove("closed")
    await store.flushed()
    let reopened = SessionStateStore(directory: directory)
    #expect(await reopened.load("a") == Data([199, 7]))
    #expect(await reopened.load("closed") == nil)
    let files = try FileManager.default.contentsOfDirectory(atPath: directory.path(percentEncoded: false))
    #expect(files == ["a.session"])
  }

  @Test func `content rule list specs refuse unsafe identifiers and huge lists`() {
    #expect(ContentRuleListSpec(identifier: "easylist", version: "2026.12.09", json: "[]") != nil)
    #expect(ContentRuleListSpec(identifier: "../x", version: "1", json: "[]") == nil)
    #expect(ContentRuleListSpec(identifier: "a", version: "", json: "[]") == nil)
    #expect(ContentRuleListSpec(identifier: "a", version: "1", json: String(repeating: " ", count: ContentRuleListSpec.longestJSON + 1)) == nil)
    #expect(ContentRuleListSpec(identifier: "a", version: "1", json: "[]")?.storeIdentifier == "a-1")
  }
}
