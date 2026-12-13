import Foundation

public nonisolated enum TabRanking {
  public static func recent(_ tabs: [IntentTab], limit: Int) -> [IntentTab] {
    Array(tabs.sorted(by: isMoreRecent).prefix(max(0, limit)))
  }

  public static func matching(_ query: String, in tabs: [IntentTab], limit: Int) -> [IntentTab] {
    let needle = LinkRules.label(query, limit: LinkRules.longestQuery)
    guard !needle.isEmpty else { return recent(tabs, limit: limit) }
    let titled = tabs.filter { $0.displayTitle.localizedStandardContains(needle) }
    let titledIDs = Set(titled.map(\.id))
    let addressed = tabs.filter { !titledIDs.contains($0.id) && $0.url.localizedStandardContains(needle) }
    return Array((titled.sorted(by: isMoreRecent) + addressed.sorted(by: isMoreRecent)).prefix(max(0, limit)))
  }

  static func isMoreRecent(_ left: IntentTab, _ right: IntentTab) -> Bool {
    left.lastActiveMs != right.lastActiveMs ? left.lastActiveMs > right.lastActiveMs : left.id < right.id
  }
}
