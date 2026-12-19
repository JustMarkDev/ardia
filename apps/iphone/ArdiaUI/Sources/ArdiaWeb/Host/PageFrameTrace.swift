#if DEBUG && canImport(WebKit)
import Foundation
import WebKit

enum PageFrameTrace {
  static func start(in view: WKWebView, detectorsSkipped: Bool) {
    let started = ProcessInfo.processInfo.systemUptime
    view.callAsyncJavaScript(script, arguments: [:], in: nil, in: .world(name: "ArdiaFrameTrace")) { result in
      guard case .success(let value) = result, let stats = value as? [String: NSNumber] else { return }
      let elapsed = Int((ProcessInfo.processInfo.systemUptime - started) * 1000)
      let first = stats["first"]?.intValue ?? -1
      let longest = stats["longest"]?.intValue ?? -1
      let stalls = stats["stalls"]?.intValue ?? -1
      let response = stats["response"]?.intValue ?? -1
      let ready = stats["ready"]?.intValue ?? -1
      let load = stats["load"]?.intValue ?? -1
      NSLog(
        "ArdiaFrameTrace skipDetection=%d elapsedMs=%d responseStartMs=%d domReadyMs=%d loadEndMs=%d firstFrameMs=%d longestGapMs=%d gapsOver100ms=%d",
        detectorsSkipped ? 1 : 0, elapsed, response, ready, load, first, longest, stalls)
    }
  }

  static let script = #"""
  return await new Promise(resolve => {
    let first, previous, longest = 0, stalls = 0;
    if (document.hidden) return resolve(null);
    let token;
    const stop = (result) => {
      document.removeEventListener("visibilitychange", visibility);
      cancelAnimationFrame(token);
      resolve(result);
    };
    const visibility = () => { if (document.hidden) stop(null); };
    document.addEventListener("visibilitychange", visibility);
    const frame = () => {
      const now = performance.now();
      if (first === undefined) first = now;
      if (previous !== undefined) {
        const gap = now - previous;
        longest = Math.max(longest, gap);
        if (gap > 100) stalls++;
      }
      previous = now;
      if (now - first >= 15000) {
        const nav = performance.getEntriesByType?.("navigation")[0];
        return stop({ first, longest, stalls, response: nav?.responseStart ?? -1,
          ready: nav?.domContentLoadedEventEnd ?? -1, load: nav?.loadEventEnd ?? -1 });
      }
      token = requestAnimationFrame(frame);
    };
    token = requestAnimationFrame(frame);
  });
  """#
}
#endif
