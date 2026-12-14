#if canImport(UIKit)
import ArdiaShell
import ArdiaWeb
import Foundation

struct BarTabs: Hashable {
  static let empty = BarTabs(.empty)

  let revision: UInt64
  let regular: [CoreTab]
  let incognito: [CoreTab]
  private let recent: [RecentTab]

  init(_ snapshot: CoreTabsSnapshot) {
    revision = snapshot.revision
    let ordered = SwipeOrder.recency(snapshot.tabs, selectedId: snapshot.selectedId)
    regular = ordered.filter { !$0.isPrivate }
    incognito = ordered.filter(\.isPrivate)
    let byRecency = snapshot.tabs.sorted { $0.lastActiveMs > $1.lastActiveMs }
    recent = byRecency.prefix(9).map { core in
      let host = NavigationPolicy.pageLink(core.url)?.host() ?? ""
      let title = !core.title.isEmpty ? core.title : (!host.isEmpty ? host : String(localized: "New Tab"))
      return RecentTab(id: core.id, title: title, isPrivate: core.isPrivate)
    }
  }

  func line(isPrivate: Bool, frozen: [String]? = nil) -> [CoreTab] {
    SwipeOrder.line(isPrivate ? incognito : regular, frozen: frozen)
  }

  func recentTabs(excluding id: String) -> [RecentTab] {
    Array(recent.filter { $0.id != id }.prefix(8))
  }
}
#endif
