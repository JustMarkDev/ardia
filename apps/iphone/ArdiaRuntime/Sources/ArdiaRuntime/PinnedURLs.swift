import ArdiaCoreKit
import Foundation

nonisolated enum PinnedURLs {
  static func contains(_ url: String, in pinned: ViewPinned) -> Bool {
    let wanted = key(url)
    for tile in pinned.tiles {
      if key(tile.tab.url) == wanted { return true }
      if tile.folder?.contains(where: { key($0.url) == wanted }) == true { return true }
    }
    return contains(wanted, sections: pinned.sections, depth: 0)
  }

  private static func contains(_ wanted: String, sections: [ViewPinnedSection], depth: Int) -> Bool {
    guard depth < 16 else { return false }
    for section in sections {
      switch section {
      case .tab(let tab):
        if key(tab.url) == wanted { return true }
      case .group(let group):
        if contains(wanted, sections: group.items, depth: depth + 1) { return true }
      }
    }
    return false
  }

  static func key(_ url: String) -> String {
    guard var components = URLComponents(string: url) else { return url }
    components.fragment = nil
    components.scheme = components.scheme?.lowercased()
    components.host = components.host?.lowercased()
    if components.path.isEmpty { components.path = "/" }
    return components.string ?? url
  }
}
