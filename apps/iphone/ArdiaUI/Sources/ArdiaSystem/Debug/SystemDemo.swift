import Foundation

public nonisolated enum SystemDemo {
  public static let macBook = SystemMac(id: "mac-1", name: "MacBook Pro")
  public static let studio = SystemMac(id: "mac-2", name: "Mac Studio")
  public static let lisbon = SharedItem(
    content: .page(CheckedLink(url: "https://en.wikipedia.org/wiki/Lisbon", host: "en.wikipedia.org")),
    title: "Lisbon - Wikipedia"
  )
  public static let links = SharedItem(content: .links([
    CheckedLink(url: "https://www.swift.org/documentation/", host: "swift.org"),
    CheckedLink(url: "https://developer.apple.com/documentation/widgetkit", host: "developer.apple.com"),
    CheckedLink(url: "https://en.wikipedia.org/wiki/Lisbon", host: "en.wikipedia.org"),
  ]))

  static let threeSpaces = [
    SystemSpace(id: "personal", name: "Personal", color: "plum", isDefault: true, isSelected: true, receivers: ["mac-1", "mac-2"]),
    SystemSpace(id: "work", name: "Work", color: "#7676F0", icon: "briefcase", receivers: ["mac-1", "mac-2"]),
    SystemSpace(id: "side", name: "Side Project", color: "orange", icon: "hammer", receivers: ["mac-1"]),
  ]

  static let moreSpaces = [
    SystemSpace(id: "reading", name: "Reading", color: "blue", receivers: ["mac-1"]),
    SystemSpace(id: "recipes", name: "Recipes", color: "red", receivers: ["mac-1"]),
    SystemSpace(id: "design", name: "Design", color: "purple", receivers: ["mac-1"]),
    SystemSpace(id: "trip", name: "Lisbon Trip", color: "orange", receivers: ["mac-1"]),
    SystemSpace(id: "home", name: "Home", color: "green", receivers: ["mac-1"]),
    SystemSpace(id: "music", name: "Music", color: "pink", receivers: ["mac-1"]),
    SystemSpace(id: "garden", name: "Garden", color: "yellow", receivers: ["mac-1"]),
    SystemSpace(id: "groceries", name: "Groceries", color: "neutral", receivers: ["mac-1"]),
  ]

  public static let snapshot = SystemSnapshot(isSyncEnabled: true, macs: [macBook], spaces: threeSpaces)
  public static let manySnapshot = SystemSnapshot(isSyncEnabled: true, macs: [macBook, studio], spaces: threeSpaces + moreSpaces)
  public static let spacelessSnapshot = SystemSnapshot(isSyncEnabled: true, macs: [SystemMac(id: "mac-3", name: "Luke’s iMac")])

  public static let macTabs = SystemSnapshot(
    isSyncEnabled: true,
    macs: [macBook, studio],
    macTabs: [
      SystemDeviceTabs(device: macBook, tabs: [
        SystemTab(title: "Swift.org - Welcome to Swift", url: "https://www.swift.org/"),
        SystemTab(title: "Lisbon - Wikipedia", url: "https://en.wikipedia.org/wiki/Lisbon"),
        SystemTab(title: "Arts - The New York Times", url: "https://www.nytimes.com/section/arts"),
        SystemTab(title: "WWDC Sessions - Apple Developer", url: "https://developer.apple.com/videos/"),
        SystemTab(title: "", url: "https://news.ycombinator.com/"),
      ]),
      SystemDeviceTabs(device: studio, tabs: [
        SystemTab(title: "Figma", url: "https://www.figma.com/files"),
        SystemTab(title: "A very long page title that keeps going well past the edge of the widget row", url: "https://example.com/long"),
      ]),
    ],
    color: "plum"
  )
}

public nonisolated extension SystemDemo {
  static let phoneTabs = SystemSnapshot(
    isSyncEnabled: true,
    color: "plum",
    recentTabs: [
      SystemTab(title: "Lisbon - Wikipedia", url: "https://en.wikipedia.org/wiki/Lisbon", tabID: "demo-recent-1"),
      SystemTab(title: "Swift.org - Welcome to Swift", url: "https://www.swift.org/", tabID: "demo-recent-2"),
      SystemTab(title: "WWDC Sessions - Apple Developer", url: "https://developer.apple.com/videos/", tabID: "demo-recent-3"),
      SystemTab(title: "", url: "https://news.ycombinator.com/", tabID: "demo-recent-4"),
    ],
    pinnedSites: [
      SystemTab(title: "Mail", url: "https://mail.example.com/"),
      SystemTab(title: "Calendar", url: "https://calendar.example.com/"),
      SystemTab(title: "GitHub", url: "https://github.com/"),
      SystemTab(title: "Figma", url: "https://www.figma.com/files"),
      SystemTab(title: "The New York Times", url: "https://www.nytimes.com/"),
      SystemTab(title: "Hacker News", url: "https://news.ycombinator.com/"),
      SystemTab(title: "Swift Forums", url: "https://forums.swift.org/"),
      SystemTab(title: "Wikipedia", url: "https://en.wikipedia.org/"),
    ]
  )
}

public nonisolated struct DiscardingOutbox: OutboxWriter {
  public init() {}
  public func enqueue(_ request: OutboxRequest) throws(OutboxFailure) {}
}
