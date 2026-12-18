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
    var document = { title: 'Page', pictureInPictureElement: null, addEventListener: function (type, handler) { listeners[type] = handler; }, querySelectorAll: function () { return elements; } };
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

  @Test func `a muted autoplaying video never shows the mini player`() throws {
    let context = try context()
    context.evaluateScript("var video = new HTMLVideoElement(); video.muted = true; fire('play', video); fire('playing', video);")
    #expect(context.evaluateScript("posted.length").toInt32() == 0)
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
