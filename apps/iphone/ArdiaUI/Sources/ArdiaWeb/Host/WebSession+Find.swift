#if canImport(UIKit) && canImport(WebKit)
import Foundation

extension WebSession {
  public static let findWait: Duration = .seconds(4)

  public func find(_ phrase: String, inTab id: String) async -> Bool {
    let deadline = ContinuousClock.now + Self.findWait
    while ContinuousClock.now < deadline {
      if liveTabID == id, let tab = existingTab(id), tab.webView != nil, tab.state.failure == nil, !tab.isPrivate {
        tab.presentFind(query: phrase)
        return true
      }
      try? await Task.sleep(for: .milliseconds(100))
      if Task.isCancelled { return false }
    }
    return false
  }
}
#endif
