import Foundation
import Testing
import WebKit
@testable import ArdiaBrowser

struct PageMediaReportTests {
  static var playing: [String: Any] { [
    "type": "media", "token": "abc123def0", "state": "playing", "hasVideo": true, "title": "Song", "artist": "Band",
    "artwork": "https://img.example.com/a.png", "duration": 200.5, "position": 12.25, "rate": 1, "canPrevious": false,
    "canNext": true, "canPictureInPicture": true, "inPictureInPicture": false, "isFullscreen": false, "plays": 2,
  ] }

  static let hostileTexts: [String] = [
    "\n", "\r", "\r\n", "\u{0C}", "\u{0B}", "\u{85}", "\u{2028}", "\u{2029}", "\u{0}", "\t", "\u{1F}", "\u{7F}", "\u{FEFF}",
    "\u{200B}", "\u{202E}", "\u{AD}", "\u{FFFD}", String(repeating: "x", count: 100_000), "javascript:alert(1)", "../../etc/passwd",
    "__proto__", "constructor", "<script>alert(1)</script>",
  ]

  @Test func readsAPlayingReport() throws {
    let report = try #require(PageMediaReport.parse(Self.playing))
    #expect(report.state == .playing)
    #expect(report.title == "Song")
    #expect(report.artworkURL == "https://img.example.com/a.png")
    #expect(report.duration == 200.5)
    #expect(report.position == 12.25)
    #expect(report.canNext && !report.canPrevious)
    #expect(report.plays == 2)
  }

  @Test func playbackGenerationsReachFullscreenCommands() throws {
    for playback in [7, Int(Int32.max)] {
      let report = try #require(PageMediaReport.parse(Self.playing.merging(["playback": playback]) { _, value in value }))
      #expect(report.playback == playback)
      let script = try #require(PageMediaCommand.pause.script(token: report.token, seconds: nil, stamp: report.playback, clock: 900, fullscreen: true))
      #expect(script.contains("\"fullscreen:pause\", 0, \(playback), 900)"))
    }
    #expect(PageMediaReport.parse(Self.playing)?.playback == 0)
    for invalid: Any in [0, -1, 1.5, 2_147_483_648, Double.infinity, Double.nan, true, "7"] {
      #expect(PageMediaReport.parse(Self.playing.merging(["playback": invalid]) { _, value in value })?.playback == 0)
    }
  }

  @Test func refusesReportsWithoutAKnownShape() {
    #expect(PageMediaReport.parse(nil) == nil)
    #expect(PageMediaReport.parse("media") == nil)
    #expect(PageMediaReport.parse(["type": "media", "token": "abc123def0", "state": "loud"]) == nil)
    #expect(PageMediaReport.parse(["type": "other", "token": "abc123def0", "state": "playing"]) == nil)
    for token: Any in ["", "ABC123DEF0", "abc", "abc123def0abc123def0", "abc 123def", "abc123def\n", 12345678, ["abc123def0"]] {
      #expect(PageMediaReport.parse(["type": "media", "token": token, "state": "playing"]) == nil)
    }
  }

  @Test func titlesComeOutAsOneShortCleanLine() {
    for hostile in Self.hostileTexts {
      for wrapped in [hostile, "A\(hostile)B", "\(hostile)\(hostile)"] {
        let text = PageMediaReport.cleanText(wrapped)
        #expect(text.count <= PageMediaReport.longestText)
        #expect(!text.unicodeScalars.contains { [.control, .format, .lineSeparator, .paragraphSeparator, .surrogate].contains($0.properties.generalCategory) && $0.value != 0x200D })
        #expect(!text.hasPrefix(" ") && !text.hasSuffix(" "))
        #expect(!text.contains("  "))
      }
    }
    #expect(PageMediaReport.cleanText("Line one\nLine two") == "Line one Line two")
    #expect(PageMediaReport.cleanText("Family 👨‍👩‍👧 song") == "Family 👨‍👩‍👧 song")
    #expect(PageMediaReport.cleanText(42) == "")
    #expect(PageMediaReport.cleanText(["title"]) == "")
  }

  @Test func artworkIsOnlyAPlainSecureAddress() {
    #expect(PageMediaReport.artwork("https://i.ytimg.com/vi/x/hq.jpg") == "https://i.ytimg.com/vi/x/hq.jpg")
    let refused: [Any] = [
      "http://img.example.com/a.png", "javascript:alert(1)", "data:image/png;base64,AAAA", "file:///etc/passwd", "ardia://open?url=x",
      "https://user:pass@img.example.com/a.png", "https:///a.png", "https://img.example.com/a b.png", "https://img.example.com/a\n.png",
      "https://img.example.com/\u{202E}gnp.a", "https://ímg.example.com/a.png", "https://img.example.com/" + String(repeating: "a", count: 3000), 42, "",
    ]
    for value in refused { #expect(PageMediaReport.artwork(value) == nil) }
  }

  @Test func numbersAreClampedAndBooleansMustBeBooleans() throws {
    var fields = Self.playing
    fields["duration"] = Double.infinity
    fields["position"] = -5
    fields["rate"] = 1000
    fields["plays"] = 1e12
    fields["hasVideo"] = 1
    fields["canNext"] = "true"
    let report = try #require(PageMediaReport.parse(fields))
    #expect(report.duration == nil)
    #expect(report.position == 0)
    #expect(report.rate == PageMediaReport.fastestRate)
    #expect(report.plays == PageMediaReport.mostPlays)
    #expect(!report.hasVideo)
    #expect(!report.canNext)
    fields["duration"] = 100
    fields["position"] = 500
    #expect(try #require(PageMediaReport.parse(fields)).position == 100)
    fields["duration"] = true
    #expect(try #require(PageMediaReport.parse(fields)).duration == nil)
  }

  @Test func framesAnnounceThemselvesAndLeaveWithTheirToken() {
    #expect(PageMediaMessage.parse(["type": "hello", "token": "abc123def0"]) == .hello(token: "abc123def0", keepsPlaying: nil))
    #expect(PageMediaMessage.parse(["type": "hello", "token": "abc123def0", "keepsPlaying": false]) == .hello(token: "abc123def0", keepsPlaying: false))
    #expect(PageMediaMessage.parse(["type": "hello", "token": "abc123def0", "keepsPlaying": 1]) == .hello(token: "abc123def0", keepsPlaying: nil))
    #expect(PageMediaReport.parse(["type": "media", "token": "abc123def0", "state": "none", "keepsPlaying": true])?.keepsPlaying == true)
    #expect(PageMediaReport.parse(["type": "media", "token": "abc123def0", "state": "none", "keepsPlaying": "yes"])?.keepsPlaying == nil)
    #expect(PageMediaMessage.parse(["type": "gone", "token": "abc123def0"]) == .gone(token: "abc123def0"))
    #expect(PageMediaMessage.parse(["type": "hello", "token": "ABC"]) == nil)
    #expect(PageMediaMessage.parse(["type": "hello"]) == nil)
  }

  @Test func anUndoReportIsOnlyEverSmallCountsForAGeneration() {
    #expect(PageMediaMessage.parse(["type": "undone", "token": "abc123def0", "generation": 4, "resumed": 2, "refused": 0]) == .undone(token: "abc123def0", generation: 4, resumed: 2, refused: 0))
    #expect(PageMediaMessage.parse(["type": "undone", "token": "abc123def0", "generation": 4, "resumed": 1e300, "refused": -3]) == .undone(token: "abc123def0", generation: 4, resumed: PageMediaDeparture.mostPausedPerFrame, refused: 0))
    #expect(PageMediaMessage.parse(["type": "undone", "token": "abc123def0", "generation": 1e300, "resumed": 1, "refused": 0]) == .undone(token: "abc123def0", generation: Int(Int32.max), resumed: 1, refused: 0))
    for bad: [String: Any] in [["generation": 0, "resumed": 1], ["generation": 4, "resumed": 0, "refused": 0], ["generation": true, "resumed": 1], ["generation": 4, "resumed": "2"], ["generation": Double.nan, "resumed": 1], ["generation": 4, "resumed": true]] {
      #expect(PageMediaMessage.parse(bad.merging(["type": "undone", "token": "abc123def0"]) { first, _ in first }) == nil)
    }
    #expect(PageMediaMessage.parse(["type": "undone", "token": "ABC", "generation": 4, "resumed": 1]) == nil)
  }

  @Test func leaveOutcomesNeedAKnownOutcome() {
    #expect(PageMediaMessage.parse(["type": "left", "token": "abc123def0", "outcome": "resumed"]) == .left(token: "abc123def0", outcome: .resumed))
    #expect(PageMediaMessage.parse(["type": "left", "token": "abc123def0", "outcome": "stolen"]) == nil)
    #expect(PageMediaMessage.parse(["type": "left", "token": "x", "outcome": "held"]) == nil)
  }
}

struct PageMediaCommandTests {
  @Test func onlyTheDepartureCarriesWhenLeavingBegan() throws {
    let depart = try #require(PageMediaCommand.depart.script(token: "abc123def0", seconds: 0, stamp: 3, clock: 900, leftAt: 850))
    #expect(depart.contains(", 3, 900, 850)"))
    let play = try #require(PageMediaCommand.play.script(token: "abc123def0", seconds: nil, clock: 900, leftAt: 850))
    #expect(!play.contains("850"))
  }

  @Test func aSeekSendsAWholeSecondAndRefusesANegativeOrUnreadableOne() throws {
    #expect(PageMediaCommand.seekSecond(41.6) == 42)
    #expect(PageMediaCommand.seekSecond(0) == 0)
    for refused in [nil, -1, .nan, .infinity, 8.0 * 24 * 3600] as [Double?] {
      #expect(PageMediaCommand.seekSecond(refused) == nil)
    }
    let seek = try #require(PageMediaCommand.seek.script(token: "abc123def0", seconds: 42, clock: 900))
    #expect(seek.contains("\"seek\", 42, 0, 900)"))
    #expect(PageMediaCommand.seek.script(token: "abc123def0", seconds: nil) == nil)
  }

  @Test func fullscreenCommandsCarryThePlaybackAndDispatchScope() throws {
    for command in [PageMediaCommand.play, .pause, .skip, .seek] {
      let script = try #require(command.script(token: "abc123def0", seconds: 15, stamp: 7, clock: 900, fullscreen: true))
      #expect(script.contains("\"fullscreen:\(command.rawValue)\", \(command == .skip || command == .seek ? 15 : 0), 7, 900)"))
      #expect(command.script(token: "abc123def0", seconds: 15, fullscreen: true) == nil)
    }
    #expect(PageMediaCommand.next.script(token: "abc123def0", seconds: nil, stamp: 7, fullscreen: true) == nil)
  }

  @Test func skipsOnlyByTheOfferedLengths() {
    #expect(PageMediaCommand.skipSeconds(15) == 15)
    #expect(PageMediaCommand.skipSeconds(-30) == -30)
    #expect(PageMediaCommand.skipSeconds(12) == nil)
    #expect(PageMediaCommand.skipSeconds(.nan) == nil)
    #expect(PageMediaCommand.skipSeconds(nil) == nil)
    for extreme in [1e100, -1e100, Double.greatestFiniteMagnitude, -Double.greatestFiniteMagnitude, 9.3e18, -9.3e18, Double.leastNonzeroMagnitude, 15.4, 15.6, -0.0, .infinity, -.infinity] {
      #expect(PageMediaCommand.skipSeconds(extreme) == nil)
    }
    #expect(PageMediaCommand.skipSeconds(15.0) == 15)
    #expect(PageMediaCommand.skipSeconds(-10) == -10)
  }

  @Test func commandScriptsCarryOnlyACheckedTokenAndANumber() throws {
    let script = try #require(PageMediaCommand.skip.script(token: "abc123def0", seconds: -10))
    #expect(script.contains("(\"abc123def0\", \"skip\", -10, 0, "))
    #expect(PageMediaCommand.skip.script(token: "abc123def0", seconds: nil) == nil)
    #expect(PageMediaCommand.play.script(token: "abc\"); alert(1); (\"", seconds: nil) == nil)
    #expect(try #require(PageMediaCommand.keepPlaying.script(token: "abc123def0", seconds: 1)).contains("\"keepPlaying\", 1, 0, "))
    #expect(script.hasSuffix("=== true"))
  }

  @Test func settingsKeepTheSkipLengthToAChoice() {
    #expect(PageMediaSettings(skipSeconds: 30).skipSeconds == 30)
    #expect(PageMediaSettings(skipSeconds: 7).skipSeconds == PageMediaCommand.standardSkip)
  }
}

struct PictureInPictureReturnTests {
  @Test func theRestoreButtonBringsTheTabBack() {
    var rule = PictureInPictureReturn()
    rule.resignedActive()
    #expect(rule.pictureInPictureEnded("tab", at: 100) == nil)
    #expect(rule.becameActive(at: 100.6) == "tab")
  }

  @Test func activatingFirstThenEndingAlsoReturns() {
    var rule = PictureInPictureReturn()
    rule.resignedActive()
    #expect(rule.becameActive(at: 50) == nil)
    #expect(rule.pictureInPictureEnded("tab", at: 50.4) == "tab")
  }

  @Test func closingThePictureInPictureInTheBackgroundStaysAway() {
    var rule = PictureInPictureReturn()
    rule.resignedActive()
    #expect(rule.pictureInPictureEnded("tab", at: 10) == nil)
    #expect(rule.becameActive(at: 40) == nil)
  }

  @Test func inTheAppAnyEndReturnsPausedOrPlaying() {
    var rule = PictureInPictureReturn()
    #expect(rule.becameActive(at: 0) == nil)
    #expect(rule.pictureInPictureEnded("tab", at: 20) == "tab", "the back button or the X on a paused video, inside the app, goes back to its tab")
    #expect(rule.playedOnAfterEnding("tab", at: 20.3) == nil, "it went back once")
    #expect(rule.pictureInPictureEnded("tab", at: 600) == "tab", "long after the app came to the front too")
  }

  @Test func aClosedTabIsForgotten() {
    var rule = PictureInPictureReturn()
    rule.resignedActive()
    _ = rule.pictureInPictureEnded("tab", at: 5)
    rule.forget("tab")
    #expect(rule.becameActive(at: 5.5) == nil)
  }
}

@MainActor
final class MediaMessages: NSObject, WKScriptMessageHandler {
  var bodies: [[String: Any]] = []

  func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
    if let body = message.body as? [String: Any] { bodies.append(body) }
  }

  func reports() -> [PageMediaReport] { bodies.compactMap(PageMediaReport.parse) }
}

@MainActor
struct PageMediaScriptTests {
  static let page = """
  <!doctype html><html><body><audio id="a" src="https://media.example.com/quiet.wav"></audio><audio id="b" src="https://media.example.com/other.wav" data-duration="9"></audio><audio id="beep" src="https://media.example.com/beep.wav" data-duration="1"></audio><script>
  window.seen = [];
  document.addEventListener("visibilitychange", () => window.seen.push(document.visibilityState));
  </script></body></html>
  """

  static let playableMedia = """
  (() => {
    const proto = HTMLMediaElement.prototype;
    const states = new WeakMap();
    const state = (element) => { if (!states.has(element)) states.set(element, { paused: true, time: 0 }); return states.get(element); };
    Object.defineProperty(proto, "paused", { configurable: true, get() { return state(this).paused; } });
    Object.defineProperty(proto, "duration", { configurable: true, get() { return Number(this.dataset.duration || 8); } });
    Object.defineProperty(proto, "currentTime", { configurable: true, get() { return state(this).time; }, set(value) { state(this).time = Math.min(Math.max(0, Number(value) || 0), 8); } });
    proto.play = function () { if (this.dataset.refuse) return Promise.reject(new Error("refused")); state(this).paused = false; this.dispatchEvent(new Event("play")); this.dispatchEvent(new Event("playing")); return Promise.resolve(); };
    proto.pause = function () { if (state(this).paused) return; state(this).paused = true; this.dispatchEvent(new Event("pause")); };
  })();
  """

  static let webKitInterruption = """
  (() => {
    const proto = HTMLMediaElement.prototype;
    const pause = proto.pause, play = proto.play;
    const restore = new Map();
    const calls = new Map();
    const played = new Set();
    proto.play = function () { played.add(this); return play.apply(this, arguments); };
    let background = false;
    proto.pause = function () { calls.set(this, (calls.get(this) ?? 0) + 1); if (background && restore.has(this)) restore.set(this, false); return pause.apply(this, arguments); };
    const holdingItsEvent = (run) => { const hold = (event) => event.stopImmediatePropagation(); window.addEventListener("pause", hold, true); try { run(); } finally { window.removeEventListener("pause", hold, true); } };
    window.__webKit = {
      enterBackground(eventHeld) { background = true; calls.clear(); new Set([...document.querySelectorAll("audio, video"), ...played]).forEach((one) => { restore.set(one, !one.paused); if (!one.paused) (eventHeld ? holdingItsEvent : (run) => run())(() => pause.call(one)); }); },
      pauseCalls(target) { return calls.get(typeof target === "string" ? document.getElementById(target) : target) ?? 0; },
      stop(one) { pause.call(one); },
      enterForeground() { background = false; const resumed = [...restore].filter(([, playing]) => playing).map(([one]) => one); restore.clear(); resumed.forEach((one) => play.call(one)); return resumed.length; },
    };
  })();
  """

  static let heldTimers = """
  (() => {
    const later = window.setTimeout;
    window.__heldTimers = [];
    window.setTimeout = function (run, delay, ...rest) {
      if (Number(delay) >= 1000) { window.__heldTimers.push(run); return 0; }
      return later.call(window, run, delay, ...rest);
    };
  })();
  """

  func load(keepsPlaying: Bool, pausedHold: TimeInterval = PageMediaScript.pausedHold, holdingLongTimers: Bool = false, holding: HeldResponses? = nil) async throws -> (WKWebView, MediaMessages) {
    let configuration = WKWebViewConfiguration()
    if let holding { configuration.setURLSchemeHandler(holding, forURLScheme: HeldResponses.scheme) }
    configuration.mediaTypesRequiringUserActionForPlayback = []
    let messages = MediaMessages()
    configuration.userContentController.add(messages, contentWorld: .page, name: PageMediaScript.handlerName)
    if holdingLongTimers { configuration.userContentController.addUserScript(WKUserScript(source: Self.heldTimers, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page)) }
    configuration.userContentController.addUserScript(WKUserScript(source: Self.playableMedia, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
    configuration.userContentController.addUserScript(WKUserScript(source: Self.webKitInterruption, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
    configuration.userContentController.addUserScript(WKUserScript(source: PageMediaScript.source(keepsPlaying: keepsPlaying, pausedHold: pausedHold), injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
    let webView = WKWebView(frame: CGRect(x: 0, y: 0, width: 400, height: 800), configuration: configuration)
    try await PageLoader().load(into: webView, Self.page, base: holding == nil ? "https://media.example.com/" : "\(HeldResponses.scheme)://media.example.com/")
    return (webView, messages)
  }

  func run(_ webView: WKWebView, _ script: String) async throws -> Any? {
    try await webView.callAsyncJavaScript(script, contentWorld: .page)
  }

  @discardableResult
  func command(_ webView: WKWebView, _ command: PageMediaCommand, token: String, seconds: Int? = nil) async throws -> Bool {
    try await webView.evaluateJavaScript(try #require(command.script(token: token, seconds: seconds)), in: nil, contentWorld: .page) as? Bool == true
  }

  func hide(_ webView: WKWebView) async throws {
    _ = try await run(webView, "document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true;")
  }

  func seen(_ webView: WKWebView) async throws -> [String]? {
    try await run(webView, "return [document.visibilityState, String(window.seen.length)]") as? [String]
  }

  func until(_ seconds: Double = 4, _ check: () async -> Bool) async throws {
    let end = Date().addingTimeInterval(seconds)
    while await !check(), Date() < end { try await Task.sleep(for: .milliseconds(50)) }
  }

  func startPlaying(_ webView: WKWebView, _ messages: MediaMessages) async throws -> PageMediaReport {
    _ = try await run(webView, "await document.getElementById('a').play(); return true;")
    try await until { messages.reports().last?.state == .playing }
    return try #require(messages.reports().last)
  }

  @Test func reportsAPlayingElementAndItsMediaSession() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    _ = try await run(webView, """
      navigator.mediaSession.metadata = new MediaMetadata({ title: "Quiet\\nsong", artist: "Nobody", artwork: [{ src: "/art.png", sizes: "192x192" }, { src: "http://plain.example.com/a.png", sizes: "96x96" }] });
      navigator.mediaSession.setActionHandler("nexttrack", () => { window.nextPressed = true; });
      return true;
      """)
    let report = try await startPlaying(webView, messages)
    #expect(report.title == "Quiet song")
    #expect(report.artist == "Nobody")
    #expect(report.artworkURL == "https://media.example.com/art.png")
    #expect(report.canNext && !report.canPrevious)
    #expect(report.duration.map { abs($0 - 8) < 0.1 } == true)
    #expect(!report.hasVideo)
  }

  @Test func commandsNeedTheFramesOwnToken() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    _ = try await run(webView, "navigator.mediaSession.setActionHandler('nexttrack', () => { window.nextPressed = true; }); return true;")
    let report = try await startPlaying(webView, messages)
    try await command(webView, .next, token: "zzzzzzzzzz")
    #expect(try await run(webView, "return window.nextPressed === true") as? Bool == false)
    try await command(webView, .next, token: report.token)
    #expect(try await run(webView, "return window.nextPressed === true") as? Bool == true)
    try await command(webView, .pause, token: report.token)
    try await until { messages.reports().last?.state == .paused }
    #expect(messages.reports().last?.state == .paused)
  }

  @Test func skipMovesByTheAskedSeconds() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let report = try await startPlaying(webView, messages)
    try await command(webView, .pause, token: report.token)
    _ = try await run(webView, "document.getElementById('a').currentTime = 1; return true;")
    try await command(webView, .skip, token: report.token, seconds: 15)
    let end = try await run(webView, "return document.getElementById('a').currentTime") as? Double ?? 0
    #expect(end > 7.5 && end <= 8)
    try await command(webView, .skip, token: report.token, seconds: -30)
    #expect(try await run(webView, "return document.getElementById('a').currentTime") as? Double == 0)
  }

  @Test func aPlayingPageKeepsBelievingItIsShown() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    #expect(try await run(webView, "return document.hidden") as? Bool == true)
    _ = try await startPlaying(webView, messages)
    _ = try await run(webView, "document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true;")
    #expect(try await run(webView, "return [document.visibilityState, String(document.hidden), String(window.seen.length)]") as? [String] == ["visible", "false", "0"])
    #expect(messages.bodies.contains { $0["type"] as? String == "left" && $0["outcome"] as? String == "held" })
    _ = try await run(webView, "document.getElementById('a').pause(); return true;")
    try await Task.sleep(for: .milliseconds(1500))
    #expect(try await run(webView, "return [document.visibilityState, String(window.seen.length)]") as? [String] == ["visible", "0"])
  }

  @Test func withTheSettingOffThePageSeesItIsHidden() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    _ = try await startPlaying(webView, messages)
    _ = try await run(webView, "document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true;")
    #expect(try await run(webView, "return [document.visibilityState, String(window.seen.length)]") as? [String] == ["hidden", "1"])
  }

  @Test func turningTheSettingOffReleasesAHeldPage() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true;")
    try await command(webView, .keepPlaying, token: report.token, seconds: 0)
    #expect(try await run(webView, "return [document.visibilityState, String(window.seen.length)]") as? [String] == ["hidden", "1"])
  }

  func helloToken(_ messages: MediaMessages) async throws -> String {
    try await until { messages.bodies.contains { $0["type"] as? String == "hello" } }
    return try #require(messages.bodies.first { $0["type"] as? String == "hello" }?["token"] as? String)
  }

  @Test func aLoadedPageTakesTheSettingBeforeItEverPlays() async throws {
    let (offPage, offMessages) = try await load(keepsPlaying: true)
    try await command(offPage, .keepPlaying, token: try await helloToken(offMessages), seconds: 0)
    _ = try await startPlaying(offPage, offMessages)
    _ = try await run(offPage, "document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true;")
    #expect(try await run(offPage, "return [document.visibilityState, String(window.seen.length)]") as? [String] == ["hidden", "1"])

    let (onPage, onMessages) = try await load(keepsPlaying: false)
    try await command(onPage, .keepPlaying, token: try await helloToken(onMessages), seconds: 1)
    _ = try await startPlaying(onPage, onMessages)
    _ = try await run(onPage, "document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true;")
    #expect(try await run(onPage, "return [document.visibilityState, String(window.seen.length)]") as? [String] == ["visible", "0"])
  }

  @Test func aRefusedPlayReportsThePausedStateAgain() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let report = try await startPlaying(webView, messages)
    try await command(webView, .pause, token: report.token)
    try await until { messages.reports().last?.state == .paused }
    let before = messages.reports().count
    _ = try await run(webView, "document.getElementById('a').dataset.refuse = '1'; return true;")
    try await command(webView, .play, token: report.token)
    try await until { messages.reports().count > before }
    #expect(messages.reports().count > before)
    #expect(messages.reports().last?.state == .paused)
  }

  @Test func aMutedSoundIsNotOffered() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    _ = try await run(webView, "const a = document.getElementById('a'); a.muted = true; await a.play(); return true;")
    try await Task.sleep(for: .milliseconds(700))
    #expect(!messages.reports().contains { $0.state == .playing })
  }

  @Test func aCommandWithNothingToControlAnswersNoAndReportsAgain() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let token = try await helloToken(messages)
    let before = messages.reports().count
    #expect(try await command(webView, .play, token: token) == false)
    try await until { messages.reports().count > before }
    #expect(messages.reports().last?.state == PageMediaReport.State.none)
    #expect(try await command(webView, .play, token: "zzzzzzzzzz") == false)
    #expect(try await command(webView, .keepPlaying, token: token, seconds: 1) == true)
  }

  @Test func aShortSoundDoesNotTakeOverFromTheLongOne() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    _ = try await startPlaying(webView, messages)
    _ = try await run(webView, "await document.getElementById('beep').play(); return true;")
    try await Task.sleep(for: .milliseconds(300))
    let last = try #require(messages.reports().last)
    #expect(last.state == .playing)
    #expect(last.duration.map { abs($0 - 8) < 0.1 } == true)
  }

  @Test func whenTheNewerSoundPausesTheOneStillPlayingIsReportedAndHeld() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let first = try await startPlaying(webView, messages)
    _ = try await run(webView, "await document.getElementById('b').play(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 9) < 0.1 } == true }
    let second = try #require(messages.reports().last)
    #expect(second.plays == first.plays + 1)
    _ = try await run(webView, "document.getElementById('b').pause(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 8) < 0.1 } == true }
    let back = try #require(messages.reports().last)
    #expect(back.state == .playing)
    #expect(back.plays == second.plays)
    try await hide(webView)
    #expect(try await seen(webView) == ["visible", "0"])
  }

  func leaveAndLetWebKitPause(_ webView: WKWebView, _ messages: MediaMessages, token: String) async throws {
    #expect(try await command(webView, .leave, token: token))
    try await hide(webView)
    _ = try await run(webView, "document.getElementById('a').pause(); return true;")
    try await until { messages.bodies.contains { $0["type"] as? String == "left" && $0["outcome"] as? String == "resumed" } }
    try await until { messages.reports().last?.state == .playing }
  }

  @Test func undoingWebKitsPauseIsNotANewStartButARestartIs() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let first = try await startPlaying(webView, messages)
    try await leaveAndLetWebKitPause(webView, messages, token: first.token)
    #expect(messages.reports().last?.plays == first.plays)
    try await command(webView, .returned, token: first.token)
    _ = try await run(webView, "document.getElementById('a').pause(); return true;")
    try await until { messages.reports().last?.state == .paused }
    _ = try await run(webView, "await document.getElementById('a').play(); return true;")
    try await until { messages.reports().last?.state == .playing }
    #expect(messages.reports().last?.plays == first.plays + 1)
  }

  func fireHeldTimers(_ webView: WKWebView) async throws -> Int {
    try await run(webView, "const held = window.__heldTimers.splice(0); held.forEach((run) => run()); return held.length;") as? Int ?? -1
  }

  @Test func aPauseAfterTheRecoveryStillLetsThePageHideAfterTheHold() async throws {
    let (webView, messages) = try await load(keepsPlaying: true, holdingLongTimers: true)
    let first = try await startPlaying(webView, messages)
    try await leaveAndLetWebKitPause(webView, messages, token: first.token)
    _ = try await run(webView, "document.getElementById('a').pause(); return true;")
    try await until { messages.reports().last?.state == .paused }
    #expect(try await run(webView, "return document.getElementById('a').paused") as? Bool == true)
    #expect(try await seen(webView) == ["visible", "0"])
    #expect(try await fireHeldTimers(webView) > 0)
    #expect(try await seen(webView) == ["hidden", "1"])
  }

  @Test func aPlayAgainKeepsTheHoldPastItsPause() async throws {
    let (webView, messages) = try await load(keepsPlaying: true, holdingLongTimers: true)
    _ = try await startPlaying(webView, messages)
    try await hide(webView)
    _ = try await run(webView, "document.getElementById('a').pause(); return true;")
    try await until { messages.reports().last?.state == .paused }
    _ = try await run(webView, "await document.getElementById('a').play(); return true;")
    try await until { messages.reports().last?.state == .playing }
    #expect(try await fireHeldTimers(webView) > 0)
    #expect(try await seen(webView) == ["visible", "0"])
  }

  @Test func aPauseWithNoPlayAfterItLetsThePageHideOnceTheHoldEnds() async throws {
    let (webView, messages) = try await load(keepsPlaying: true, holdingLongTimers: true)
    _ = try await startPlaying(webView, messages)
    try await hide(webView)
    _ = try await run(webView, "document.getElementById('a').pause(); return true;")
    try await until { messages.reports().last?.state == .paused }
    #expect(try await seen(webView) == ["visible", "0"])
    #expect(try await fireHeldTimers(webView) > 0)
    #expect(try await seen(webView) == ["hidden", "1"])
  }

  @Test func aRestoredPageSaysWhichSettingItHas() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    let token = try await helloToken(messages)
    #expect(messages.bodies.first { $0["type"] as? String == "hello" }?["keepsPlaying"] as? Bool == true)
    try await command(webView, .keepPlaying, token: token, seconds: 0)
    _ = try await run(webView, "window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })); return true;")
    try await until { messages.bodies.filter { $0["type"] as? String == "hello" }.count == 2 }
    #expect(messages.bodies.last { $0["type"] as? String == "hello" }?["keepsPlaying"] as? Bool == false)
    try await until { messages.reports().last?.keepsPlaying == false }
    #expect(messages.reports().last?.keepsPlaying == false)
  }

  @Test func withTheSettingOffAPauseOnLeavingStaysPaused() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    #expect(try await command(webView, .pause, token: report.token))
    try await hide(webView)
    try await Task.sleep(for: .milliseconds(800))
    #expect(try await run(webView, "return document.getElementById('a').paused") as? Bool == true)
    #expect(messages.reports().last?.state == .paused)
    #expect(try await seen(webView) == ["hidden", "1"])
  }

  func depart(_ webView: WKWebView, token: String, flags: Int, generation: Int = 1, leftAt: Int = 0) async throws -> Int {
    try await webView.evaluateJavaScript(try #require(PageMediaCommand.depart.script(token: token, seconds: flags, stamp: generation, leftAt: leftAt)), in: nil, contentWorld: .page) as? Int ?? -1
  }

  func returned(_ webView: WKWebView, token: String, undo: Int) async throws -> Bool {
    try await webView.evaluateJavaScript(try #require(PageMediaCommand.returned.script(token: token, seconds: nil, stamp: undo)), in: nil, contentWorld: .page) as? Bool == true
  }

  func blockUntilReleased(_ webView: WKWebView, _ holding: HeldResponses) {
    webView.evaluateJavaScript("(() => { const held = new XMLHttpRequest(); held.open('GET', '/hold', false); held.send(); return held.responseText; })()", in: nil, in: .page) { result in
      if case .failure(let error) = result { holding.ended(failing: error) } else { holding.ended(failing: nil) }
    }
  }

  func calibrate(_ webView: WKWebView, token: String) async throws {
    for _ in 0..<5 { #expect(try await command(webView, .sync, token: token)) }
  }

  func undoneMessages(_ messages: MediaMessages) -> [[String: Any]] {
    messages.bodies.filter { $0["type"] as? String == "undone" }
  }

  @Test func aDepartureWebKitRunsAfterTheReturnIsUndoneAndTheResumeIsReported() async throws {
    let holding = HeldResponses()
    defer { holding.release() }
    let (webView, messages) = try await load(keepsPlaying: false, holding: holding)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "await document.getElementById('b').play(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 9) < 0.1 } == true }
    try await calibrate(webView, token: report.token)
    blockUntilReleased(webView, holding)
    guard await holding.waitUntilHolding(within: .seconds(10)) else {
      if let failure = holding.failure { Issue.record(failure, "the page's held request failed before it was held") }
      else { Issue.record("the page never held its request within 10 s, so the departure can't be queued behind it") }
      return
    }
    var departed: Any?
    webView.evaluateJavaScript(try #require(PageMediaCommand.depart.script(token: report.token, seconds: 0, stamp: 4)), in: nil, in: .page) { departed = try? $0.get() }
    webView.evaluateJavaScript(try #require(PageMediaCommand.returned.script(token: report.token, seconds: nil, stamp: 4)), in: nil, in: .page) { _ in }
    try await Task.sleep(for: .milliseconds(300))
    holding.release()
    try await until(10) { !undoneMessages(messages).isEmpty }
    #expect(departed as? Int == 2)
    #expect(try await paused(webView, ["a", "b"]) == [false, false])
    #expect(undoneMessages(messages).first?["resumed"] as? Int == 2)
    #expect(undoneMessages(messages).first?["generation"] as? Int == 4)
  }

  @Test func aDepartureWebKitRanBeforeTheReturnStaysPausedThoughItsAnswerCameLate() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "await document.getElementById('b').play(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 9) < 0.1 } == true }
    try await calibrate(webView, token: report.token)
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 4) == 2)
    #expect(try await returned(webView, token: report.token, undo: 4))
    try await Task.sleep(for: .milliseconds(200))
    #expect(try await paused(webView, ["a", "b"]) == [true, true])
    #expect(undoneMessages(messages).isEmpty)
  }

  func paused(_ webView: WKWebView, _ ids: [String]) async throws -> [Bool] {
    let reads = ids.map { "document.getElementById('\($0)').paused" }.joined(separator: ", ")
    return try await run(webView, "return [\(reads)]") as? [Bool] ?? []
  }

  @Test func departingPausesEveryPlayingElementIncludingOnesNeverReported() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "const beep = document.getElementById('beep'); beep.loop = true; await beep.play(); await document.getElementById('b').play(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 9) < 0.1 } == true }
    #expect(try await paused(webView, ["a", "b", "beep"]) == [false, false, false])
    #expect(try await depart(webView, token: report.token, flags: 0) == 3)
    #expect(try await paused(webView, ["a", "b", "beep"]) == [true, true, true])
    #expect(try await depart(webView, token: report.token, flags: 0) == 0)
  }

  func webKit(_ webView: WKWebView, _ call: String) async throws -> Int {
    try await run(webView, "return window.__webKit.\(call) ?? 0;") as? Int ?? -1
  }

  func leavingBegins() async throws -> Int {
    try await Task.sleep(for: .milliseconds(20))
    let left = PageMediaDeparture.clock()
    try await Task.sleep(for: .milliseconds(20))
    return left
  }

  @Test func withTheSettingOffADepartureBeforeWebKitsBackgroundPauseStaysPausedOnReturn() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 1)
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 0)
    try await Task.sleep(for: .milliseconds(200))
    #expect(try await paused(webView, ["a"]) == [true])
  }

  @Test func withTheSettingOffWebKitsBackgroundPauseBeforeTheDepartureStaysPausedOnReturn() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await paused(webView, ["a"]) == [true])
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls('a')") == 1)
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 0)
    try await Task.sleep(for: .milliseconds(200))
    #expect(try await paused(webView, ["a"]) == [true])
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 4) == 0)
  }

  @Test func webKitsPauseWhoseEventIsStillHeldIsCancelledByTheDepartureToo() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    _ = try await webKit(webView, "enterBackground(true)")
    #expect(try await paused(webView, ["a"]) == [true])
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls('a')") == 1)
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 0)
    try await Task.sleep(for: .milliseconds(200))
    #expect(try await paused(webView, ["a"]) == [true])
  }

  @Test func aPauseThePageAskedForJustBeforePlayingAgainDoesNotHideWebKitsPause() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    try await calibrate(webView, token: report.token)
    _ = try await run(webView, "const a = document.getElementById('a'); a.pause(); await a.play(); return true;")
    let left = try await leavingBegins()
    try await Task.sleep(for: .milliseconds(300))
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls('a')") == 1)
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 0)
    #expect(try await paused(webView, ["a"]) == [true])
  }

  @Test func aDetachedPlayerWebKitPausedAfterLeavingBeganIsReachedToo() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "window.kept = new Audio('https://media.example.com/kept.wav'); await window.kept.play(); return true;")
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls(window.kept)") == 1)
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 0)
    #expect(try await run(webView, "return window.kept.paused") as? Bool == true)
  }

  @Test func theDepartureLeavesMediaPausedBeforeLeavingBeganNeverPlayedOrGivenANewSourceUntouched() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, """
      const b = document.getElementById('b'); await b.play(); b.pause();
      const beep = document.getElementById('beep'); await beep.play(); window.__webKit.stop(beep);
      const fresh = document.createElement('audio'); fresh.id = 'fresh'; fresh.src = 'https://media.example.com/fresh.wav'; document.body.appendChild(fresh); await fresh.play(); fresh.dispatchEvent(new Event('emptied'));
      const idle = document.createElement('audio'); idle.id = 'idle'; idle.src = 'https://media.example.com/idle.wav'; document.body.appendChild(idle);
      return true;
      """)
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    for id in ["b", "beep", "fresh", "idle"] { #expect(try await webKit(webView, "pauseCalls('\(id)')") == 0, "\(id)") }
    #expect(try await webKit(webView, "pauseCalls('a')") == 1)
  }

  @Test func aFrameWithNoEarlierClockReadingUsesTheDeparturesOwn() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    let left = try await leavingBegins()
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls('a')") == 1)
  }

  @Test func theFollowUpOfTheSameDepartureReachesAnElementWebKitPausedAfterTheFirstPass() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "const b = document.getElementById('b'); await b.play(); Object.defineProperty(b, 'webkitDisplayingFullscreen', { value: true, configurable: true }); return true;")
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    #expect(try await depart(webView, token: report.token, flags: 2, generation: 3, leftAt: left) == 1)
    _ = try await webKit(webView, "enterBackground()")
    #expect(try await depart(webView, token: report.token, flags: 0, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls('b')") == 1)
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 0)
    #expect(try await paused(webView, ["a", "b"]) == [true, true])
  }

  nonisolated static let sparedBy = [
    "Object.defineProperty(document.getElementById('a'), 'webkitPresentationMode', { value: 'picture-in-picture', configurable: true });",
    "Object.defineProperty(document.getElementById('a'), 'webkitDisplayingFullscreen', { value: true, configurable: true });",
    "Object.defineProperty(document, 'fullscreenElement', { value: document.getElementById('a'), configurable: true });",
    "",
  ]

  @Test(arguments: zip(sparedBy, [0, 2, 4, 1]))
  func webKitsPauseOfAnElementTheDepartureSparesIsLeftForWebKitToResume(spare: String, flags: Int) async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    try await calibrate(webView, token: report.token)
    let left = try await leavingBegins()
    _ = try await webKit(webView, "enterBackground()")
    _ = try await run(webView, spare + " return true;")
    #expect(try await depart(webView, token: report.token, flags: flags, generation: 3, leftAt: left) == 0)
    #expect(try await webKit(webView, "pauseCalls('a')") == 0)
    #expect(try await returned(webView, token: report.token, undo: 3))
    #expect(try await webKit(webView, "enterForeground()") == 1)
    try await Task.sleep(for: .milliseconds(200))
    #expect(try await paused(webView, ["a"]) == [false])
  }
  @Test func departingSparesThePickedElementOnlyWhenAskedAndOneAlreadyFloating() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "await document.getElementById('b').play(); Object.defineProperty(document.getElementById('beep'), 'webkitPresentationMode', { value: 'picture-in-picture' }); await document.getElementById('beep').play(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 9) < 0.1 } == true }
    #expect(try await depart(webView, token: report.token, flags: 1) == 1)
    #expect(try await paused(webView, ["a", "b", "beep"]) == [true, false, false])
    #expect(try await depart(webView, token: "zzzzzzzzzz", flags: 0) == 0)
  }

  @Test func aFullScreenVideoIsSparedOnlyForTheGraceAndPausedByTheFollowUpUnlessItFloats() async throws {
    let (webView, messages) = try await load(keepsPlaying: false)
    let report = try await startPlaying(webView, messages)
    _ = try await run(webView, "Object.defineProperty(document.getElementById('a'), 'webkitDisplayingFullscreen', { value: true, configurable: true }); return true;")
    #expect(try await depart(webView, token: report.token, flags: 2) == 0)
    #expect(try await paused(webView, ["a"]) == [false])
    #expect(try await depart(webView, token: report.token, flags: 0) == 1)
    #expect(try await paused(webView, ["a"]) == [true])
    _ = try await run(webView, "const a = document.getElementById('a'); Object.defineProperty(a, 'webkitPresentationMode', { value: 'picture-in-picture', configurable: true }); await a.play(); return true;")
    #expect(try await depart(webView, token: report.token, flags: 0) == 0)
    #expect(try await paused(webView, ["a"]) == [false])
  }

  @Test func shortSoundsNeverPushOutALongOneStillPlaying() async throws {
    let (webView, messages) = try await load(keepsPlaying: true)
    _ = try await startPlaying(webView, messages)
    _ = try await run(webView, """
      for (let i = 0; i < 9; i++) { const ding = document.createElement('audio'); ding.dataset.duration = '1'; document.body.appendChild(ding); await ding.play(); await ding.pause(); }
      await document.getElementById('b').play();
      return true;
      """)
    try await until { messages.reports().last?.duration.map { abs($0 - 9) < 0.1 } == true }
    _ = try await run(webView, "document.getElementById('b').pause(); return true;")
    try await until { messages.reports().last?.duration.map { abs($0 - 8) < 0.1 } == true }
    #expect(messages.reports().last?.state == .playing)
    try await hide(webView)
    #expect(try await seen(webView) == ["visible", "0"])
  }

  @Test func thePageCannotTakeTheCommandEntry() async throws {
    let (webView, _) = try await load(keepsPlaying: true)
    let kept = try await run(webView, "try { window.__ardiaMediaCommand = () => 'mine'; } catch (_) {} return window.__ardiaMediaCommand('zzzzzzzzzz', 'play', 0) === false;") as? Bool
    #expect(kept == true)
  }
}

struct PageMediaRetentionTests {
  typealias Candidate = PageMediaRetention.Candidate

  @Test func playingPagesComeBeforeNewerPausedOnes() {
    let kept = PageMediaRetention.kept([
      Candidate(id: "a", audible: true, startedAt: 10, pausedAt: nil),
      Candidate(id: "b", audible: false, startedAt: 20, pausedAt: 25),
      Candidate(id: "c", audible: false, startedAt: 30, pausedAt: 35),
    ], now: 40)
    #expect(kept.audible == ["a"])
    #expect(kept.paused == ["c", "b"])
    #expect(kept.nextExpiry == 25 + PageMediaRetention.pausedFor)
  }

  @Test func pausedPagesExpire() {
    let kept = PageMediaRetention.kept([Candidate(id: "b", audible: false, startedAt: 0, pausedAt: 0)], now: PageMediaRetention.pausedFor + 1)
    #expect(kept.audible.isEmpty && kept.paused.isEmpty && kept.nextExpiry == nil)
  }

  @Test func everyAudiblePageIsKeptAndOnlyPausedOnesAreBounded() {
    let kept = PageMediaRetention.kept([
      Candidate(id: "a", audible: true, startedAt: 1, pausedAt: nil),
      Candidate(id: "b", audible: true, startedAt: 2, pausedAt: nil),
      Candidate(id: "c", audible: true, startedAt: 3, pausedAt: nil),
      Candidate(id: "d", audible: false, startedAt: 4, pausedAt: 5),
      Candidate(id: "e", audible: false, startedAt: 5, pausedAt: 6),
      Candidate(id: "f", audible: false, startedAt: 6, pausedAt: 7),
    ], now: 8)
    #expect(kept.audible == ["c", "b", "a"])
    #expect(kept.paused == ["f", "e"])
  }
}

@MainActor
struct MediaRosterTests {
  @Test func anAudiblePageOutlivesTheLimitAndMemoryPressureWhileAPausedOneOnlyOutlivesTheLimit() {
    let roster = LivePageRoster<FakePage>(limit: 6)
    let ids = (0..<8).map { _ in UUID() }
    let pages = ids.map { _ in FakePage() }
    for (id, page) in zip(ids, pages) { roster.register(page, for: id) }
    roster.kept = [ids[0]]
    roster.keptWhileMemoryAllows = [ids[1]]
    for id in ids { roster.activate(id) }
    #expect(pages[0].isLive)
    #expect(pages[1].isLive)
    #expect(roster.liveIDs.count == 6)
    roster.discardAll(keeping: [ids[7]])
    #expect(pages[0].isLive)
    #expect(!pages[1].isLive)
    #expect(pages[7].isLive)
  }

  @Test func threePlayingPagesAllOutliveATightLimitAndMemoryPressure() {
    let roster = LivePageRoster<FakePage>(limit: 2)
    let ids = (0..<6).map { _ in UUID() }
    let pages = ids.map { _ in FakePage() }
    for (id, page) in zip(ids, pages) { roster.register(page, for: id) }
    let kept = PageMediaRetention.kept((0..<3).map { PageMediaRetention.Candidate(id: String($0), audible: true, startedAt: Double($0), pausedAt: nil) } + [PageMediaRetention.Candidate(id: "3", audible: false, startedAt: 3, pausedAt: 3)], now: 4)
    roster.kept = Set(kept.audible.compactMap { Int($0) }.map { ids[$0] })
    roster.keptWhileMemoryAllows = Set(kept.paused.compactMap { Int($0) }.map { ids[$0] })
    for id in ids { roster.activate(id) }
    #expect(pages[0].isLive && pages[1].isLive && pages[2].isLive && pages[3].isLive)
    roster.discardAll(keeping: [ids[5]])
    #expect(pages[0].isLive && pages[1].isLive && pages[2].isLive)
    #expect(!pages[3].isLive && !pages[4].isLive)
    #expect(pages[5].isLive)
  }
}

struct PageMediaDepartureTests {
  typealias Frame = PageMediaDeparture.Frame

  @Test func withTheSettingOffEveryKnownFrameIsToldToPauseAndOnlyAnAcceptedFloatIsSpared() {
    let music = Frame(pageID: "music", token: "aaaaaa")
    let video = Frame(pageID: "video", token: "bbbbbb")
    let quiet = Frame(pageID: "quiet", token: "cccccc")
    let accepted = PageMediaDeparture.orders([music, video, quiet, music], keepsPlaying: false, pictureInPictureSupported: true, floating: video, floatAccepted: true)
    #expect(accepted.map(\.frame) == [music, video, quiet])
    #expect(accepted.map(\.argument) == [2, 3, 2])
    let refused = PageMediaDeparture.orders([music, video], keepsPlaying: false, pictureInPictureSupported: false, floating: video, floatAccepted: false)
    #expect(refused.map(\.argument) == [0, 0])
    #expect(PageMediaDeparture.orders([music], keepsPlaying: true, pictureInPictureSupported: true, floating: nil, floatAccepted: false).isEmpty)
  }

  @Test func theFollowUpTakesBackEveryExemptionOnlyWhenSomethingWasSpared() {
    let video = Frame(pageID: "video", token: "bbbbbb")
    let music = Frame(pageID: "music", token: "aaaaaa")
    #expect(PageMediaDeparture.followUp([video, music, video], keepsPlaying: false, spared: true) == [PageMediaDeparture.Order(frame: video, sparesPicked: false, sparesFullscreen: false), PageMediaDeparture.Order(frame: music, sparesPicked: false, sparesFullscreen: false)])
    #expect(PageMediaDeparture.followUp([video], keepsPlaying: false, spared: false).isEmpty)
    #expect(PageMediaDeparture.followUp([video], keepsPlaying: true, spared: true).isEmpty)
  }

  @Test func theDepartScriptReturnsANumber() throws {
    let script = try #require(PageMediaCommand.depart.script(token: "abc123def0", seconds: 3))
    #expect(script.contains("\"depart\", 3, 0, "))
    #expect(script.hasSuffix(": 0"))
  }
}

@MainActor
final class ManualTimer {
  private var pending: [CheckedContinuation<Void, Never>] = []
  private(set) var armed = 0

  func wait(_ limit: Duration) async {
    armed += 1
    await withCheckedContinuation { pending.append($0) }
  }

  func fire() {
    let firing = pending
    pending.removeAll()
    for one in firing { one.resume() }
  }
}

@MainActor
final class HeldDeparture {
  var away = true
  var awayChecksLeft: Int?
  var known: Set<PageMediaDeparture.Frame>
  var sent: [PageMediaDeparture.Order] = []
  var counted: [(String, Bool)] = []
  var late: [(String, Bool)] = []
  var floatsAsked: [PageMediaDeparture.Frame] = []
  let timer = ManualTimer()
  private var waiting: [(frame: PageMediaDeparture.Frame, answer: CheckedContinuation<Int, Never>)] = []
  private var floating: [CheckedContinuation<Bool, Never>] = []

  init(_ frames: [PageMediaDeparture.Frame]) {
    known = Set(frames)
  }

  var pending: Int { waiting.count }

  func run(privacy: [String: Bool], answerLimit: Duration = .milliseconds(500), realTime: Bool = false) -> PageMediaDepartureRun {
    let timer = self.timer
    let manual: PageMediaDepartureRun.Timer = { @MainActor limit in await timer.wait(limit) }
    return PageMediaDepartureRun(privacy: privacy, answerLimit: answerLimit, timer: realTime ? PageMediaDepartureRun.sleeping : manual, hooks: .init(
      stillAway: { [weak self] in
        guard let self else { return false }
        guard let left = self.awayChecksLeft else { return self.away }
        self.awayChecksLeft = left - 1
        return left > 0 && self.away
      },
      knows: { [weak self] frame in self?.known.contains(frame) ?? false },
      depart: { [weak self] order in
        guard let self else { return 0 }
        self.sent.append(order)
        return await withCheckedContinuation { self.waiting.append((order.frame, $0)) }
      },
      counted: { [weak self] pageID, isPrivate in self?.counted.append((pageID, isPrivate)) },
      late: { [weak self] pageID, isPrivate in self?.late.append((pageID, isPrivate)) }
    ))
  }

  func answer(_ paused: Int) {
    waiting.removeFirst().answer.resume(returning: paused)
  }

  func answer(_ paused: Int, from frame: PageMediaDeparture.Frame) {
    guard let index = waiting.firstIndex(where: { $0.frame == frame }) else { return }
    waiting.remove(at: index).answer.resume(returning: paused)
  }

  func answerTheRest() {
    while !waiting.isEmpty { answer(0) }
    while !floating.isEmpty { floating.removeFirst().resume(returning: false) }
    timer.fire()
  }

  func float(_ frame: PageMediaDeparture.Frame) async -> Bool {
    floatsAsked.append(frame)
    return await withCheckedContinuation { floating.append($0) }
  }

  func answerFloat(_ accepted: Bool) {
    floating.removeFirst().resume(returning: accepted)
  }

  func until(_ condition: () -> Bool) async {
    for _ in 0..<100_000 where !condition() { await Task.yield() }
  }

  func quiet() async {
    for _ in 0..<50 { await Task.yield() }
  }
}

@MainActor
struct PageMediaDepartureRunTests {
  typealias Frame = PageMediaDeparture.Frame
  let music = Frame(pageID: "music", token: "aaaaaa")
  let video = Frame(pageID: "video", token: "bbbbbb")

  func orders(_ frames: [Frame]) -> [PageMediaDeparture.Order] {
    PageMediaDeparture.orders(frames, keepsPlaying: false, pictureInPictureSupported: false, floating: nil, floatAccepted: false)
  }

  @Test func everyOrderOfARunCarriesWhenTheRunWasCreatedTheFollowUpToo() async {
    let before = PageMediaDeparture.clock()
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: [:])
    let after = PageMediaDeparture.clock()
    #expect(before <= run.leftAt && run.leftAt <= after)
    let first = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 }
    held.answerTheRest()
    _ = await first.value
    let followUp = Task { await run.run(PageMediaDeparture.followUp([music], keepsPlaying: false, spared: true)) }
    await held.until { held.pending == 1 }
    held.answerTheRest()
    _ = await followUp.value
    #expect(held.sent.count == 3)
    #expect(held.sent.allSatisfy { $0.leftAt == run.leftAt })
  }

  @Test func comingBackWhileAnswersArePendingDropsThemAndCountsNothing() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false])
    let work = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 }
    #expect(held.sent.map(\.frame) == [music, video])
    held.away = false
    held.answer(1)
    held.answer(2)
    #expect(await work.value == 0)
    #expect(held.counted.isEmpty)
    #expect(await run.run(orders([music, video])) == 0)
    #expect(held.sent.count == 2)
    held.answerTheRest()
  }

  @Test func aRunThatIsNoLongerCurrentSendsNothingAtAll() async {
    let held = HeldDeparture([music])
    held.away = false
    #expect(await held.run(privacy: [:]).run(orders([music])) == 0)
    #expect(held.sent.isEmpty)
  }

  @Test func comingBackBetweenTheOrderAndItsSubmissionSubmitsNothing() async {
    let held = HeldDeparture([music])
    held.awayChecksLeft = 2
    let run = held.run(privacy: ["music": false])
    #expect(await run.run(orders([music])) == 0)
    #expect(held.sent.isEmpty)
    #expect(run.unconfirmed.isEmpty)
    #expect(held.late.isEmpty)
    held.answerTheRest()
  }

  @Test func aPrivatePageClosedBeforeItsAnswerIsNeverCounted() async {
    let held = HeldDeparture([music])
    let run = held.run(privacy: ["music": true])
    let work = Task { await run.run(orders([music])) }
    await held.until { held.pending == 1 }
    held.known.remove(music)
    held.answer(1)
    #expect(await work.value == 0)
    #expect(held.counted.isEmpty)
    held.answerTheRest()
  }

  @Test func aCountKeepsThePrivacyFromTheStartAndAPageWithNoneIsPrivate() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": true])
    let work = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 }
    held.answer(2, from: music)
    await held.until { held.counted.count == 1 }
    held.answer(1, from: video)
    #expect(await work.value == 3)
    #expect(held.counted.map(\.0) == ["music", "video"])
    #expect(held.counted.map(\.1) == [true, true])
    held.answerTheRest()
  }

  @Test func aFrameThatNeverAnswersDoesNotHoldUpTheOthers() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false])
    let work = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 }
    #expect(Set(held.sent.map(\.frame)) == [music, video])
    held.answer(1, from: video)
    await held.until { held.counted.count == 1 }
    #expect(held.counted.map(\.0) == ["video"])
    held.answerTheRest()
    _ = await work.value
  }

  @Test func whenItsBoundFiresARunEndsWithoutTheAnswerThatNeverCameAndALateOneIsNotCounted() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": true, "video": false])
    let work = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 && held.timer.armed == 2 }
    held.answer(2, from: video)
    await held.until { held.counted.count == 1 }
    held.timer.fire()
    #expect(await work.value == 2)
    #expect(held.counted.map(\.0) == ["video"])
    #expect(held.late.map(\.0) == ["music"])
    #expect(held.late.map(\.1) == [true])
    held.answer(5, from: music)
    await held.quiet()
    #expect(held.counted.map(\.0) == ["video"])
    held.answerTheRest()
  }

  @Test func onRealTimeARunWithAFrameThatNeverAnswersEndsSoonAfterItsBound() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false], answerLimit: .milliseconds(200), realTime: true)
    let clock = ContinuousClock()
    let work = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 }
    let started = clock.now
    held.answer(1, from: video)
    guard await value(of: work, within: .seconds(20)) != nil else {
      Issue.record("the run didn't end within 20 s of its 200 ms bound")
      held.answerTheRest()
      return
    }
    #expect(clock.now - started < .seconds(20))
    held.answerTheRest()
  }

  func value(of work: Task<Int, Never>, within limit: Duration) async -> Int? {
    await withCheckedContinuation { (continuation: CheckedContinuation<Int?, Never>) in
      let first = PageMediaFirstAnswer(continuation)
      let watchdog = Task { @MainActor in
        try? await Task.sleep(for: limit)
        first.give(nil)
      }
      Task { @MainActor in
        let total = await work.value
        watchdog.cancel()
        first.give(total)
      }
    }
  }

  @Test func aPictureInPictureAnswerThatNeverComesHoldsUpNoOtherPageAndTheVideoIsPausedOnceItsBoundFires() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false])
    let work = Task { await run.firstPass([music, video], floating: video, pictureInPictureSupported: true) { await held.float($0) } }
    await held.until { held.floatsAsked == [video] && held.pending == 1 && held.timer.armed == 2 }
    #expect(held.sent.map(\.frame) == [music])
    #expect(held.sent.map(\.argument) == [2])
    held.answer(1, from: music)
    await held.until { held.counted.count == 1 }
    #expect(held.counted.map(\.0) == ["music"])
    await held.quiet()
    #expect(held.sent.map(\.frame) == [music])
    held.timer.fire()
    await held.until { held.pending == 1 }
    #expect(held.sent.map(\.frame) == [music, video])
    #expect(held.sent.last?.argument == 2)
    held.answer(1, from: video)
    #expect(await work.value == 2)
    #expect(held.counted.map(\.0) == ["music", "video"])
    #expect(held.late.isEmpty)
    held.answerTheRest()
  }

  @Test func aVideoThatStartedFloatingIsSparedByTheFirstPass() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false])
    let work = Task { await run.firstPass([music, video], floating: video, pictureInPictureSupported: true) { await held.float($0) } }
    await held.until { held.floatsAsked == [video] }
    held.answerFloat(true)
    await held.until { held.pending == 2 }
    #expect(held.sent.map(\.frame) == [music, video])
    #expect(held.sent.map(\.argument) == [2, 3])
    held.answer(1, from: music)
    held.answer(0, from: video)
    #expect(await work.value == 1)
    held.answerTheRest()
  }

  @Test func withNothingFloatingTheFirstPassSendsEveryFrameAtOnceWithoutAskingToFloat() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false])
    let work = Task { await run.firstPass([music, video], floating: nil, pictureInPictureSupported: false) { await held.float($0) } }
    await held.until { held.pending == 2 }
    #expect(held.floatsAsked.isEmpty)
    #expect(held.sent.map(\.argument) == [0, 0])
    held.answerTheRest()
    #expect(await work.value == 0)
  }

  @Test func aPageIsCountedOnceAcrossTheFirstPassAndTheFollowUp() async {
    let held = HeldDeparture([music])
    let run = held.run(privacy: ["music": false])
    let first = Task { await run.run(orders([music])) }
    await held.until { held.pending == 1 }
    held.answer(1)
    _ = await first.value
    let followUp = Task { await run.run(PageMediaDeparture.followUp([music], keepsPlaying: false, spared: true)) }
    await held.until { held.pending == 1 }
    held.answer(1)
    _ = await followUp.value
    #expect(held.sent.map(\.argument) == [0, 0])
    #expect(held.counted.count == 1)
    held.answerTheRest()
  }

  @Test func aPauseThatHadNotAnsweredWhenArdiaCameBackIsLeftToUndoEvenIfItAnswersLater() async {
    let held = HeldDeparture([music, video])
    let run = held.run(privacy: ["music": false, "video": false])
    let work = Task { await run.run(orders([music, video])) }
    await held.until { held.pending == 2 }
    #expect(run.unconfirmed == [music, video])
    held.answer(1, from: music)
    await held.until { held.counted.count == 1 }
    held.away = false
    #expect(run.unconfirmed == [video])
    held.answer(1, from: video)
    _ = await work.value
    #expect(run.unconfirmed == [video])
    held.answerTheRest()
  }

  @Test func aPauseAnsweredWhileStillAwayIsConfirmedEvenAfterItsBound() async {
    let held = HeldDeparture([music])
    let run = held.run(privacy: ["music": false])
    let work = Task { await run.run(orders([music])) }
    await held.until { held.pending == 1 && held.timer.armed == 1 }
    held.timer.fire()
    _ = await work.value
    #expect(held.late.map(\.0) == ["music"])
    #expect(run.unconfirmed == [music])
    held.answer(1, from: music)
    await held.until { run.unconfirmed.isEmpty }
    #expect(run.unconfirmed.isEmpty)
    held.answerTheRest()
  }
}

struct PageMediaReturnTests {
  typealias Frame = PageMediaDeparture.Frame
  let a = Frame(pageID: "a", token: "aaaaaa")
  let b = Frame(pageID: "b", token: "bbbbbb")
  let c = Frame(pageID: "c", token: "cccccc")

  @Test func everyReportingFrameReturnsOnceAndOnlyUnconfirmedOnesUndoTheirDeparture() {
    let plan = PageMediaDeparture.returns(reporting: [a, b, a], unconfirmed: [b, c], departure: 7)
    #expect(plan.map(\.frame) == [a, b, c])
    #expect(plan.map(\.undo) == [0, 7, 7])
    #expect(PageMediaDeparture.returns(reporting: [a], unconfirmed: [a], departure: -3).map(\.undo) == [0])
  }

  @Test func everyCommandCarriesArdiasClockAndOnlyDepartReturnedAndPictureInPictureTheirGeneration() throws {
    #expect(try #require(PageMediaCommand.depart.script(token: "abc123def0", seconds: 2, stamp: 7, clock: 123_456)).contains("\"depart\", 2, 7, 123456, 0)"))
    #expect(try #require(PageMediaCommand.returned.script(token: "abc123def0", seconds: nil, stamp: 7, clock: 9)).contains("\"returned\", 0, 7, 9)"))
    #expect(try #require(PageMediaCommand.pictureInPicture.script(token: "abc123def0", seconds: nil, stamp: 7, clock: 9)).contains("\"pictureInPicture\", 0, 7, 9)"))
    #expect(try #require(PageMediaCommand.returned.script(token: "abc123def0", seconds: nil, stamp: -4, clock: -9)).contains("\"returned\", 0, 0, 0)"))
    #expect(try #require(PageMediaCommand.pause.script(token: "abc123def0", seconds: nil, stamp: 7, clock: 9)).contains("\"pause\", 0, 0, 9)"))
    #expect(try #require(PageMediaCommand.sync.script(token: "abc123def0", seconds: nil, clock: 9)).contains("\"sync\", 0, 0, 9)"))
  }

  @Test func ardiasClockIsWholeMillisecondsOfUptimeAndNeverNegative() {
    #expect(PageMediaDeparture.clock(uptime: 12.3456) == 12_345)
    #expect(PageMediaDeparture.clock(uptime: -1) == 0)
    #expect(PageMediaDeparture.clock(uptime: .nan) == 0)
    #expect(PageMediaDeparture.clock(uptime: .infinity) == 0)
    #expect(PageMediaDeparture.clock(uptime: 1e300) == 9_000_000_000_000)
    #expect(PageMediaDeparture.clock() > 0)
  }
}

struct PageMediaDepartureAnswerTests {
  @Test func aPageAnswerIsOnlyEverASmallCount() {
    #expect(PageMediaDeparture.pausedCount(NSNumber(value: 2)) == 2)
    #expect(PageMediaDeparture.pausedCount(NSNumber(value: 2.9)) == 2)
    #expect(PageMediaDeparture.pausedCount(NSNumber(value: 1e300)) == PageMediaDeparture.mostPausedPerFrame)
    #expect(PageMediaDeparture.pausedCount(NSNumber(value: Int.max)) == PageMediaDeparture.mostPausedPerFrame)
    #expect(PageMediaDeparture.pausedCount(NSNumber(value: Double.greatestFiniteMagnitude)) == PageMediaDeparture.mostPausedPerFrame)
    for nothing: Any? in [NSNumber(value: -1), NSNumber(value: Int.min), NSNumber(value: -1e300), NSNumber(value: Double.nan), NSNumber(value: Double.infinity), NSNumber(value: -Double.infinity), NSNumber(value: 0.5), NSNumber(value: true), "5", [5], nil] {
      #expect(PageMediaDeparture.pausedCount(nothing) == 0)
    }
  }
}

@MainActor
struct PageMediaDepartureSumTests {
  @Test func extremeAnswersFromManyFramesAddUpWithoutOverflowAndCountEachPageOnce() async {
    let frames = (0..<64).map { PageMediaDeparture.Frame(pageID: "page\($0 % 8)", token: "token\($0)") }
    let answers = [Int.max, Int.min, -1, 0, 1, 1000, 1001, Int.max - 1]
    var counted: [String] = []
    var asked = 0
    let run = PageMediaDepartureRun(privacy: [:], hooks: .init(
      stillAway: { true },
      knows: { _ in true },
      depart: { _ in
        defer { asked += 1 }
        return answers[asked % answers.count]
      },
      counted: { pageID, _ in counted.append(pageID) }
    ))
    let total = await run.run(PageMediaDeparture.orders(frames, keepsPlaying: false, pictureInPictureSupported: false, floating: nil, floatAccepted: false))
    let perRound = 1000 + 0 + 0 + 0 + 1 + 1000 + 1000 + 1000
    #expect(total == perRound * 8)
    #expect(asked == 64)
    #expect(Set(counted).count == counted.count)
  }
}

struct ColorHexTests {
  @Test func colourChannelsBecomeBytesWhateverThePageColourHolds() {
    #expect(ColorHex.string(red: 1, green: 0, blue: 0.5) == "#FF0080")
    #expect(ColorHex.byte(.nan) == 0)
    #expect(ColorHex.byte(.infinity) == 255)
    #expect(ColorHex.byte(-.infinity) == 0)
    #expect(ColorHex.byte(-3) == 0)
    #expect(ColorHex.byte(7) == 255)
    #expect(ColorHex.string(red: .nan, green: .infinity, blue: -.infinity) == "#00FF00")
  }
}

@MainActor
final class HeldResponses: NSObject, WKURLSchemeHandler {
  static let scheme = "ardia-held"
  private var held: [any WKURLSchemeTask] = []
  private var waiting: [CheckedContinuation<Bool, Never>] = []
  private var over = false
  private(set) var failure: (any Error)?

  func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
    guard task.request.url?.path == "/hold" else {
      answer(task)
      return
    }
    held.append(task)
    wake(true)
  }

  func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
    held.removeAll { $0 === task }
  }

  func waitUntilHolding(within limit: Duration) async -> Bool {
    if !held.isEmpty { return true }
    if over { return false }
    let deadline = Task { @MainActor [weak self] in
      try? await Task.sleep(for: limit)
      if !Task.isCancelled { self?.wake(false) }
    }
    let holding = await withCheckedContinuation { waiting.append($0) }
    deadline.cancel()
    return holding
  }

  func ended(failing error: (any Error)?) {
    over = true
    if failure == nil { failure = error }
    wake(!held.isEmpty)
  }

  private func wake(_ holding: Bool) {
    let ready = waiting
    waiting.removeAll()
    for one in ready { one.resume(returning: holding) }
  }

  func release(failing error: (any Error)? = nil) {
    let releasing = held
    held.removeAll()
    for task in releasing {
      if let error { task.didFailWithError(error) } else { answer(task) }
    }
  }

  private func answer(_ task: any WKURLSchemeTask) {
    guard let url = task.request.url, let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "text/plain"]) else { return }
    task.didReceive(response)
    task.didReceive(Data("released".utf8))
    task.didFinish()
  }
}

struct BlankPageRecoveryTests {
  @Test func aPageThatDrewBeforeAndComesBackBlankIsHostedAgainThenReloaded() {
    #expect(BlankPageRecovery.next(after: .none, drewThisDocumentBefore: true) == .rehost)
    #expect(BlankPageRecovery.next(after: .rehost, drewThisDocumentBefore: true) == .reload)
    #expect(BlankPageRecovery.next(after: .reload, drewThisDocumentBefore: true) == .none, "one reload, then it stops")
  }

  @Test func aPageThatIsBlankByDesignIsLeftAlone() {
    #expect(BlankPageRecovery.next(after: .none, drewThisDocumentBefore: false) == .none)
  }

  @Test func aDrawCountsOnlyWhereItsSnapshotWasTaken() {
    let drewAtTop = BlankPageRecovery.DrawnPlace(document: 4, offset: .zero)
    let blankAfterAScroll = BlankPageRecovery.DrawnPlace(document: 4, offset: CGPoint(x: 0, y: 640))
    #expect(drewAtTop != blankAfterAScroll, "a page scrolled while its probe was classified never drew where it went blank")
    #expect(BlankPageRecovery.next(after: .none, drewThisDocumentBefore: drewAtTop == blankAfterAScroll) == .none)
    #expect(BlankPageRecovery.DrawnPlace(document: 4, offset: CGPoint(x: 0.4, y: 639.6)) == blankAfterAScroll, "sub-point jitter is the same place")
    #expect(BlankPageRecovery.DrawnPlace(document: 5, offset: .zero) != drewAtTop, "another document never drew")
  }
}
