#if canImport(JavaScriptCore)
import JavaScriptCore
import Testing
@testable import ArdiaWeb

@Suite struct PreviewIdleTests {
  @Test(arguments: [true, false])
  func previewWaitsForFramesAndAvailableIdleTime(hasIdleCallback: Bool) throws {
    let context = try #require(JSContext())
    context.evaluateScript("""
      var frame, idle, ready = false;
      function requestAnimationFrame(next) { frame = next; }
      var requestIdleCallback = \(hasIdleCallback) ? (next => idle = next) : undefined;
      (async () => { \(PageScripts.previewIdle) })().then(() => ready = true);
      """)
    context.evaluateScript("frame()")
    #expect(!context.evaluateScript("ready").toBool())
    context.evaluateScript("frame()")
    if hasIdleCallback {
      #expect(!context.evaluateScript("ready").toBool())
      context.evaluateScript("idle()")
    }
    #expect(context.evaluateScript("ready").toBool())
  }
}
#endif
