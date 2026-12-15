#if canImport(UIKit) && canImport(WebKit)
import ArdiaDesign
import ArdiaShell
import Foundation

public struct PagePeek: Identifiable {
  public let id: UUID
  public let tab: WebTab
  public let sourceID: String

  public var isPrivate: Bool { tab.isPrivate }
}

extension WebSession {
  func peek(_ url: URL, from source: WebTab) {
    guard let model, !source.isPeek, NavigationPolicy.isWebPage(url) else { return }
    guard let validated = try? model.core.validateExternalUrl(url.absoluteString, source: .page),
      let page = NavigationPolicy.pageLink(validated.url)
    else {
      model.toasts.show(.noAppCanOpen())
      return
    }
    closePeek()
    let id = UUID()
    let tab = WebTab(id: "peek-\(id.uuidString)", isPrivate: source.isPrivate, url: page, title: "", session: self, isPeek: true)
    tab.makeLive()
    peek = PagePeek(id: id, tab: tab, sourceID: source.id)
    haptics?.play(.impact)
  }

  public func closePeek() {
    guard let peek else { return }
    self.peek = nil
    peek.tab.discard()
  }

  @discardableResult
  public func openPeekAsTab() -> Bool {
    guard let peek, let model else { return false }
    let tab = peek.tab
    guard let address = tab.state.url ?? tab.state.failure?.failingURL,
      let validated = try? model.core.validateExternalUrl(address.absoluteString, source: .page)
    else {
      model.toasts.show(.noAppCanOpen())
      return false
    }
    self.peek = nil
    guard model.openPage(validated, isPrivate: tab.isPrivate) else {
      self.peek = peek
      return false
    }
    guard let id = model.selectedTab?.id, existingTab(id) == nil else {
      tab.discard()
      return false
    }
    adoptPeek(tab, as: id)
    return true
  }
}
#endif
