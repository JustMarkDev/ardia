#if canImport(JavaScriptCore)
import JavaScriptCore
import Testing
@testable import ArdiaWeb

@Suite struct MediaReporterTests {
  static let harness = """
    var posted = [];
    var bodies = [];
    var listeners = {};
    var window = { webkit: { messageHandlers: { ardiaMedia: { postMessage: function (body) { posted.push(body.state); bodies.push(body); } } } } };
    var navigator = {};
    var elements = [];
    var scans = 0;
    var document = { title: 'Page', pictureInPictureElement: null, addEventListener: function (type, handler) { listeners[type] = handler; }, querySelectorAll: function () { scans++; return elements; },
      getElementsByTagName: function () { scans++; return elements; } };
    function HTMLMediaElement() { this.muted = false; this.volume = 1; this.paused = false; this.duration = 10; this.currentTime = 0; this.playbackRate = 1; }
    function HTMLVideoElement() { HTMLMediaElement.call(this); }
    HTMLVideoElement.prototype = Object.create(HTMLMediaElement.prototype);
    function fire(type, element) { listeners[type]({ target: element }); }
    """

  func context() throws -> JSContext {
    let context = try #require(JSContext())
    context.evaluateScript(Self.harness)
    context.evaluateScript(PageScripts.mediaReporter)
    return context
  }

  private func backgroundPlays(before: String = "", during: String) throws -> Int32 {
    let context = try context()
    context.evaluateScript("""
      var now = 1000, plays = 0, events = {};
      Date.now = () => now;
      function AbortController() { this.signal = {}; this.abort = () => { this.signal.aborted = true; }; }
      var clip = new HTMLVideoElement();
      clip.isConnected = true;
      clip.play = () => { plays++; return Promise.reject('declined'); };
      clip.pause = () => { clip.paused = true; events.pause?.(); };
      elements = [clip];
      document.visibilityState = 'visible';
      document.addEventListener = clip.addEventListener = (type, handle, options) => {
        events[type] = () => { if (!options.signal.aborted) { handle({ isTrusted: true }); } };
      };
      function hide() { document.visibilityState = 'hidden'; events.visibilitychange?.(); }
      fire('playing', clip);
      \(before)
      (function (deadline) { \(PageScripts.prepareVideoDeparture) })(2500);
      \(during)
      """)
    #expect(context.exception == nil)
    return context.evaluateScript("plays").toInt32()
  }

  @Test func `only a playing inline video paused immediately before hiding gets one play request`() throws {
    #expect(try backgroundPlays(during: "clip.pause(); hide(); clip.pause(); hide();") == 1)
    #expect(try backgroundPlays(before: "clip.paused = true;", during: "clip.pause(); hide();") == 0)
    #expect(try backgroundPlays(before: "clip.webkitPresentationMode = 'fullscreen';", during: "clip.pause(); hide();") == 0)
    #expect(try backgroundPlays(during: "hide(); clip.pause();") == 0)
    #expect(try backgroundPlays(during: "clip.pause(); now += 251; hide();") == 0)
    #expect(try backgroundPlays(during: "now += 1501; clip.pause(); hide();") == 0)
  }

  @Test func `user pauses and interruptions cancel background playback recovery`() throws {
    let pause = PageScripts.mediaCommand(.pause, skipSeconds: 15)
    #expect(try backgroundPlays(during: "(function () { \(pause) })(); hide();") == 0)
    #expect(try backgroundPlays(during: "events.pointerdown(); clip.pause(); hide();") == 0)
    #expect(try backgroundPlays(during: "clip.pause(); window.__ardiaCancelDeparture(); hide();") == 0)
    #expect(try backgroundPlays(during: "navigator.mediaSession = { playbackState: 'paused' }; clip.pause(); hide();") == 0)
    #expect(try backgroundPlays(during: "navigator.audioSession = { state: 'interrupted' }; clip.pause(); hide();") == 0)
  }

  @Test func `a muted autoplaying video never shows the mini player`() throws {
    let context = try context()
    context.evaluateScript("var video = new HTMLVideoElement(); video.muted = true; fire('play', video); fire('playing', video);")
    #expect(context.evaluateScript("posted.length").toInt32() == 0)
  }

  @Test func mutedAndThrottledUpdatesSkipVideoLookups() throws {
    let context = try context()
    context.evaluateScript("""
      Date.now = () => 10000;
      var clip = new HTMLVideoElement();
      elements = [clip];
      clip.muted = true;
      fire('playing', clip);
      for (let i = 0; i < 400; i++) fire('timeupdate', clip);
      """)
    #expect(context.evaluateScript("scans").toInt32() == 0)
    context.evaluateScript("clip.muted = false; fire('volumechange', clip); scans = 0; fire('timeupdate', clip);")
    #expect(context.evaluateScript("scans").toInt32() == 0)
    #expect(context.evaluateScript("posted.length").toInt32() == 1)
  }

  @Test func emptyHiddenRulesOnlyClearAnExistingPage() throws {
    let context = try context()
    let clear = ElementZapScript.source(for: .apply, selectors: [])
    context.evaluateScript("function clearPage() { \(clear) } clearPage();")
    #expect(context.evaluateScript("!window.__ardiaZap && scans === 0").toBool())
    context.evaluateScript("window.__ardiaZap = { apply: selectors => posted.push(selectors.length) }; clearPage();")
    #expect(context.evaluateScript("posted[0] === 0").toBool())
    #expect(ElementZapScript.source(for: .apply, selectors: ["aside"]) == ElementZapScript.source)
    #expect(ElementZapScript.source(for: .start, selectors: []) == ElementZapScript.source)
  }

  @Test func `media with sound is reported, and a muted video reports once it is unmuted`() throws {
    let context = try context()
    context.evaluateScript("var song = new HTMLMediaElement(); fire('play', song);")
    #expect(context.evaluateScript("posted.join(',')").toString() == "playing")
    context.evaluateScript("var video = new HTMLVideoElement(); video.volume = 0; fire('play', video); video.volume = 1; fire('volumechange', video);")
    #expect(context.evaluateScript("posted.join(',')").toString() == "playing,playing")
  }

  @Test func `entering and leaving Picture in Picture reports the change straight away`() throws {
    let context = try context()
    context.evaluateScript("var video = new HTMLVideoElement(); fire('play', video); video.webkitPresentationMode = 'picture-in-picture'; fire('webkitpresentationmodechanged', video);")
    #expect(context.evaluateScript("bodies.map(function (body) { return body.pip; }).join(',')").toString() == "false,true")
    context.evaluateScript("video.webkitPresentationMode = 'inline'; video.paused = true; fire('webkitpresentationmodechanged', video);")
    #expect(context.evaluateScript("bodies[2].pip + ',' + bodies[2].state").toString() == "false,paused")
  }

  @Test func onlyTrustedVideoExitsRequestAnInlinePageEvenWhenMuted() throws {
    let context = try context()
    context.evaluateScript("""
      var video = new HTMLVideoElement();
      video.muted = true;
      listeners.webkitendfullscreen({target: video, isTrusted: false});
      listeners.webkitendfullscreen({target: new HTMLMediaElement(), isTrusted: true});
      listeners.webkitendfullscreen({target: video, isTrusted: true});
      """)
    #expect(context.exception == nil)
    #expect(context.evaluateScript("bodies.length").toInt32() == 1)
    #expect(context.evaluateScript("bodies[0]").toString() == "videoFullscreenEnded")
  }

  func run(_ command: MediaCommand, on setup: String) throws -> JSContext {
    let context = try context()
    context.evaluateScript(setup)
    context.evaluateScript("var answer = (function () {\n\(PageScripts.mediaCommand(command, skipSeconds: 15))\n})();")
    return context
  }

  static let page = """
    function video(paused) { var one = new HTMLVideoElement(); one.paused = paused; one.modes = []; one.webkitSupportsPresentationMode = function () { return true; }; one.webkitSetPresentationMode = function (mode) { this.modes.push(mode); this.webkitPresentationMode = mode; }; return one; }
    var song = new HTMLMediaElement();
    var idle = video(true);
    var playing = video(false);
    elements = [song, idle, playing];
    """

  @Test func `the Picture in Picture button floats the playing video, not an audio element or the first video`() throws {
    let context = try run(.pictureInPicture, on: Self.page)
    #expect(context.evaluateScript("playing.modes.join(',')").toString() == "picture-in-picture")
    #expect(context.evaluateScript("idle.modes.length").toInt32() == 0)
  }

  @Test func `manual pop out only enters Picture in Picture`() throws {
    let setup = Self.page + "fire('playing', playing);"
    let entering = try run(.enterPictureInPicture, on: setup)
    #expect(entering.evaluateScript("playing.modes.join(',')").toString() == "picture-in-picture")
    let floating = try run(.enterPictureInPicture, on: setup + "playing.webkitPresentationMode = 'picture-in-picture';")
    #expect(floating.evaluateScript("playing.modes.length").toInt32() == 0)
  }

  @Test func `return only cancels the automatic request that owns this video`() throws {
    let context = try context()
    context.evaluateScript(Self.page + """
      playing.isConnected = true;
      fire('playing', playing);
      async function request(id) { \(PageScripts.requestAutomaticPiP) }
      async function cancel(id) { \(PageScripts.cancelAutomaticPiP) }
      var exits = 0, finish;
      document.pictureInPictureEnabled = true;
      playing.requestPictureInPicture = () => new Promise(resolve => {
        finish = () => {
          document.pictureInPictureElement = playing;
          fire('enterpictureinpicture', playing);
          resolve();
        };
      });
      document.exitPictureInPicture = () => {
        exits++;
        document.pictureInPictureElement = null;
        fire('leavepictureinpicture', playing);
      };
      request('first');
      cancel('first');
      finish();
      """)
    #expect(context.exception == nil)
    #expect(context.evaluateScript("exits").toInt32() == 1)
    context.evaluateScript("""
      request('second');
      cancel('second');
      (function () { \(PageScripts.mediaCommand(.enterPictureInPicture, skipSeconds: 15)) })();
      finish();
      """)
    #expect(context.exception == nil)
    #expect(context.evaluateScript("exits").toInt32() == 1)
    #expect(context.evaluateScript("bodies.map(body => body.autoPip).join(',')").toString() == ",first,,")
  }

  @Test func `pause stops what is playing even while another video floats`() throws {
    let context = try run(.pause, on: Self.page + "song.paused = true; idle.webkitPresentationMode = 'picture-in-picture'; playing.pause = function () { this.paused = true; };")
    #expect(context.evaluateScript("playing.paused").toBool())
  }

  @Test func `leaving the screen pauses every playing element except the floating one`() throws {
    let setup = Self.page + "var other = video(false); elements.push(other); song.paused = false; playing.webkitPresentationMode = 'picture-in-picture'; [song, other, playing].forEach(function (one) { one.pause = function () { this.paused = true; }; });"
    let context = try run(.pauseUnlessFloating, on: setup)
    #expect(context.evaluateScript("song.paused + ',' + other.paused + ',' + playing.paused").toString() == "true,true,false")
  }

  @Test func `leaving with Picture in Picture available spares full-screen videos and pauses the rest`() throws {
    let setup = Self.page + """
      var native = video(false); native.webkitPresentationMode = 'fullscreen';
      var shown = video(false); shown.webkitDisplayingFullscreen = true;
      var inside = video(false);
      var outside = video(false);
      var loud = new HTMLMediaElement();
      document.fullscreenElement = { contains: function (one) { return one === inside || one === loud; } };
      elements = [native, shown, inside, outside, loud, playing];
      elements.forEach(function (one) { one.pause = function () { this.paused = true; }; });
      """
    let context = try run(.pauseUnlessFloatingOrFullScreen, on: setup)
    #expect(context.evaluateScript("[native, shown, inside, outside, loud, playing].map(function (one) { return one.paused; }).join(',')").toString() == "false,false,false,true,true,true")
  }

  @Test func `another element's events never clear a floating video's report`() throws {
    let context = try context()
    context.evaluateScript("var clip = new HTMLVideoElement(); elements = [clip]; fire('play', clip); clip.webkitPresentationMode = 'picture-in-picture'; fire('webkitpresentationmodechanged', clip); var song = new HTMLMediaElement(); fire('ended', song);")
    #expect(context.evaluateScript("bodies[bodies.length - 1].pip + ',' + bodies[bodies.length - 1].state").toString() == "true,playing")
  }

  @Test func `the Picture in Picture button brings a floating video back inline`() throws {
    let context = try run(.pictureInPicture, on: Self.page + "idle.webkitPresentationMode = 'picture-in-picture';")
    #expect(context.evaluateScript("idle.modes.join(',')").toString() == "inline")
    #expect(context.evaluateScript("playing.modes.length").toInt32() == 0)
  }
}
#endif
