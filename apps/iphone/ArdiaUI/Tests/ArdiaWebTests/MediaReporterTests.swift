#if canImport(JavaScriptCore)
import JavaScriptCore
import Testing
@testable import ArdiaWeb

@Suite struct MediaReporterTests {
  static let harness = """
    var posted = [];
    var listeners = {};
    var window = { webkit: { messageHandlers: { ardiaMedia: { postMessage: function (body) { posted.push(body.state); } } } } };
    var navigator = {};
    var document = { title: 'Page', addEventListener: function (type, handler) { listeners[type] = handler; } };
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
}
#endif
