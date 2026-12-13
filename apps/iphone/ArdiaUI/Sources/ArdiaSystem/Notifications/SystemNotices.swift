import Foundation

public nonisolated enum SystemNotices {
  public static let downloadKey = "download"
  public static let urlKey = "url"
  public static let downloadsThread = "downloads"
  public static let openAction = "open"
  public static let filesAction = "files"
  public static let longestName = 120

  public static func download(id: UUID, name: String, isPrivate: Bool) -> NotificationDraft {
    let shown = LinkRules.label(name, limit: longestName)
    return NotificationDraft(
      id: "download." + id.uuidString.lowercased(),
      title: String(localized: "Download Finished"),
      body: isPrivate || shown.isEmpty ? "" : shown,
      category: .download,
      thread: downloadsThread,
      isPassive: false,
      filterCriteria: downloadsThread,
      info: [downloadKey: id.uuidString.lowercased()]
    )
  }

  public static func macTabs(_ tabs: [ReceivedTabNotice]) -> [NotificationDraft] {
    var order: [String] = []
    var byDevice: [String: [ReceivedTabNotice]] = [:]
    for tab in tabs where WebLink.clean(tab.url) != nil {
      let key = LinkRules.isCleanID(tab.deviceID) ? tab.deviceID.lowercased() : "mac"
      if byDevice[key] == nil { order.append(key) }
      byDevice[key, default: []].append(tab)
    }
    return order.compactMap { key in
      guard let group = byDevice[key], let first = group.first else { return nil }
      let device = LinkRules.label(first.device, limit: 60)
      let title = device.isEmpty ? String(localized: "Mac") : device
      let space = group.allSatisfy({ $0.spaceID == first.spaceID }) ? first.spaceID.flatMap(cleanSpace) : nil
      if group.count == 1, let url = WebLink.clean(first.url) {
        let page = LinkRules.title(first.title)
        return NotificationDraft(
          id: "mac-tabs." + key + "." + UUID().uuidString.lowercased(),
          title: title,
          body: page.isEmpty ? (WebLink.host(of: url) ?? url) : page,
          category: .macTabs,
          thread: "mac-tabs." + key,
          isPassive: true,
          filterCriteria: space,
          info: [urlKey: url]
        )
      }
      return NotificationDraft(
        id: "mac-tabs." + key + "." + UUID().uuidString.lowercased(),
        title: title,
        body: String(localized: "\(group.count) Tabs"),
        category: .macTabs,
        thread: "mac-tabs." + key,
        isPassive: true,
        filterCriteria: space,
        info: [:]
      )
    }
  }

  static func cleanSpace(_ id: String) -> String? {
    IntentInput.spaceID(id)
  }
}
