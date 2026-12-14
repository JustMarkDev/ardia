import Foundation

nonisolated public struct PinnedLink: Hashable, Sendable {
  public var key: String
  public var url: String

  public init(key: String, url: String) {
    self.key = key
    self.url = url
  }

  public static func folderKey(pin: String, url: String) -> String {
    pin + "\u{1F}" + url
  }
}

nonisolated public struct PinnedTabs: Hashable, Sendable {
  private var opened: [String: String] = [:]

  public init() {}

  public func tab(for link: PinnedLink, in snapshot: CoreTabsSnapshot) -> String? {
    let open = snapshot.tabs.filter { !$0.isPrivate }
    if let id = opened[link.key], open.contains(where: { $0.id == id }) { return id }
    let wanted = Self.addressKey(link.url)
    return open.first { Self.addressKey($0.url) == wanted }?.id
  }

  public mutating func remember(_ link: PinnedLink, tab id: String) {
    opened[link.key] = id
  }

  public static func addressKey(_ url: String) -> String {
    guard var components = URLComponents(string: url) else { return url }
    components.fragment = nil
    components.scheme = components.scheme?.lowercased()
    components.host = components.host?.lowercased()
    if components.path.isEmpty { components.path = "/" }
    return components.string ?? url
  }
}

extension AppModel {
  public func pinnedTab(for link: PinnedLink) -> String? {
    pinnedTabs.tab(for: link, in: tabs)
  }

  public func openPinned(_ link: PinnedLink) -> Bool {
    if let id = pinnedTab(for: link) {
      guard selectTab(id: id) else { return false }
      pinnedTabs.remember(link, tab: id)
      return true
    }
    guard let validated = try? core.validateExternalUrl(link.url, source: .sync), validated.kind == .web else { return false }
    guard openPage(validated), let opened = selectedTab?.id else { return false }
    pinnedTabs.remember(link, tab: opened)
    return true
  }
}
