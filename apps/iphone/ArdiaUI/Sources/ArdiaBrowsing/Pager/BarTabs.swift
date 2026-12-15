#if canImport(UIKit)
import ArdiaShell
import ArdiaWeb
import Foundation

struct BarTabs: Hashable {
  static let empty = BarTabs(.empty)

  let revision: UInt64
  let regular: [CoreTab]
  let incognito: [CoreTab]
  private let recent: [CoreTab]

  init(_ snapshot: CoreTabsSnapshot) {
    revision = snapshot.revision
    let ordered = SwipeOrder.recency(snapshot.tabs, selectedId: snapshot.selectedId)
    regular = ordered.filter { !$0.isPrivate }
    incognito = ordered.filter(\.isPrivate)
    recent = snapshot.tabs.sorted { $0.lastActiveMs > $1.lastActiveMs }
  }

  func line(isPrivate: Bool, frozen: [String]? = nil, scope: SpaceScope = .unsplit, selectedId: String? = nil) -> [CoreTab] {
    let side = isPrivate ? incognito : SwipeOrder.scoped(regular, to: scope, keeping: selectedId)
    return SwipeOrder.line(side, frozen: frozen)
  }

  func recentTabs(excluding id: String, scope: SpaceScope = .unsplit) -> [RecentTab] {
    SwipeOrder.recent(recent, excluding: id, scope: scope).map { core in
      let host = NavigationPolicy.pageLink(core.url)?.host() ?? ""
      let title = !core.title.isEmpty ? core.title : (!host.isEmpty ? host : String(localized: "New Tab"))
      return RecentTab(id: core.id, title: title, isPrivate: core.isPrivate)
    }
  }
}
#endif
