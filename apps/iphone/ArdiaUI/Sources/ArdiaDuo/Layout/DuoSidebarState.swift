import ArdiaShell
import Foundation
import Observation

@Observable
public final class DuoSidebarState {
  public static let shared = DuoSidebarState()

  public private(set) var isShown = false
  public private(set) var openings = 0

  public init() {}

  public func show(_ shown: Bool) {
    guard isShown != shown else { return }
    isShown = shown
    if shown { openings += 1 }
  }

  public static func leavesDeck(hiding: Bool, surface: Surface, selected: CoreTab?) -> Bool {
    hiding && surface == .deck && selected == nil
  }

  public static func handsDeckBack(surface: Surface, selected: CoreTab?) -> Bool {
    surface == .deck && selected?.hasPage == true
  }
}

nonisolated public enum DuoTabTitle {
  public static let newTab = "New Tab"

  public static func title(_ tab: CoreTab) -> String {
    if !tab.title.isEmpty { return tab.title }
    if let host = host(tab.url), !host.isEmpty { return host }
    return newTab
  }

  public static func host(_ url: String) -> String? {
    guard let host = URLComponents(string: url)?.host else { return nil }
    return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
  }
}
