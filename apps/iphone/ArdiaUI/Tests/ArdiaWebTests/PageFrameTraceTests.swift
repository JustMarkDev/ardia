#if DEBUG && canImport(JavaScriptCore) && canImport(WebKit)
import JavaScriptCore
import Testing
@testable import ArdiaWeb

@Suite struct PageFrameTraceTests {
  private func trace() throws -> JSContext {
    let context = try #require(JSContext())
    context.evaluateScript("""
      var now = 0, pending, visibility, result;
      var performance = { now: () => now };
      var document = {
        hidden: false,
        addEventListener: (_, callback) => visibility = callback,
        removeEventListener: () => visibility = null
      };
      function requestAnimationFrame(callback) { pending = callback; return 1; }
      function cancelAnimationFrame() { pending = null; }
      function step(time) { now = time; pending(); }
      (async () => { \(PageFrameTrace.script) })().then(value => result = value);
      """)
    return context
  }

  @Test func measuresFiveSecondStallSeparatelyFromStartup() throws {
    let context = try trace()
    context.evaluateScript("performance.getEntriesByType = () => [{responseStart: 150, domContentLoadedEventEnd: 650, loadEventEnd: 0}];")
    context.evaluateScript("step(800); step(900); step(5900); for (let i = 6000; i <= 15800; i += 100) step(i);")
    #expect(context.evaluateScript("result.first === 800 && result.longest === 5000 && result.stalls === 1").toBool())
    #expect(context.evaluateScript("result.response === 150 && result.ready === 650 && result.load === 0").toBool())
    #expect(context.evaluateScript("pending === null && visibility === null").toBool())
  }

  @Test func discardsBackgroundTime() throws {
    let context = try trace()
    context.evaluateScript("step(50); document.hidden = true; visibility();")
    #expect(context.evaluateScript("result === null && pending === null && visibility === null").toBool())
  }
}
#endif
