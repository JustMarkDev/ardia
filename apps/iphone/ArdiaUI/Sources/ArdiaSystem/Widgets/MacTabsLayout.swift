import Foundation

public nonisolated enum MacTabsLayout {
  public static func rowLimit(size: SystemWidgetSize, roomyType: Bool) -> Int {
    switch size {
    case .large: roomyType ? 7 : 6
    case .medium, .small: roomyType ? 3 : 2
    }
  }

  public static func sections(_ snapshot: SystemSnapshot, size: SystemWidgetSize, roomyType: Bool) -> [SystemDeviceTabs] {
    var remaining = rowLimit(size: size, roomyType: roomyType)
    var result: [SystemDeviceTabs] = []
    for group in snapshot.macTabs where !group.tabs.isEmpty {
      guard remaining > (result.isEmpty ? 0 : 1) else { break }
      if !result.isEmpty { remaining -= 1 }
      let tabs = Array(group.tabs.prefix(remaining))
      remaining -= tabs.count
      result.append(SystemDeviceTabs(device: group.device, tabs: tabs))
      if size != .large { break }
    }
    return result
  }

  public static func link(for tab: SystemTab, key: LinkKey?) -> URL? {
    guard let clean = WebLink.clean(tab.url) else { return SystemLink.macTabs.url(signedWith: key) }
    return SystemLink.open(url: clean).url(signedWith: key) ?? SystemLink.macTabs.url(signedWith: key)
  }
}
