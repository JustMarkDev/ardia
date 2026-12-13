#if canImport(UIKit) && canImport(WebKit)
import ArdiaShell
import Foundation
import WebKit

extension WebSession {
  public func shareItems(for url: String) -> [Any] {
    guard let link = URL(string: url) else { return [] }
    guard let id = model?.selectedTab?.id, let tab = existingTab(id), !tab.isPrivate, let webView = tab.webView,
      tab.state.shareableURL == link
    else { return [link] }
    return [link, webView]
  }
}
#endif
