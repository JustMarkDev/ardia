import AppIntents
import ArdiaIntegration
import ArdiaSystem

nonisolated struct ArdiaShortcuts: AppShortcutsProvider {
  static let shortcutTileColor: ShortcutTileColor = .navy

  static func refresh() {
    updateAppShortcutParameters()
  }

  static var appShortcuts: [AppShortcut] {
    AppShortcut(
      intent: SearchWithArdiaIntent(),
      phrases: [
        "Search with \(.applicationName)",
        "Search the web with \(.applicationName)",
        "Start a search in \(.applicationName)",
      ],
      shortTitle: "Search",
      systemImageName: "magnifyingglass"
    )
    AppShortcut(
      intent: VoiceSearchIntent(),
      phrases: [
        "Voice search with \(.applicationName)",
        "Search by voice in \(.applicationName)",
      ],
      shortTitle: "Voice Search",
      systemImageName: "mic"
    )
    AppShortcut(
      intent: OpenTabIntent(),
      phrases: [
        "Open \(\.$target) in \(.applicationName)",
        "Switch to \(\.$target) in \(.applicationName)",
        "Go to my \(\.$target) tab in \(.applicationName)",
      ],
      shortTitle: "Open Tab",
      systemImageName: "square.on.square"
    )
    AppShortcut(
      intent: SummarizePageIntent(),
      phrases: [
        "Summarize this page in \(.applicationName)",
        "Summarize \(\.$target) in \(.applicationName)",
        "What’s this page about in \(.applicationName)",
      ],
      shortTitle: "Summarize Page",
      systemImageName: "text.line.magnify"
    )
    AppShortcut(
      intent: OpenBookmarkIntent(),
      phrases: [
        "Open \(\.$target) bookmark in \(.applicationName)",
        "Open my \(\.$target) bookmark in \(.applicationName)",
      ],
      shortTitle: "Open Bookmark",
      systemImageName: "book"
    )
    AppShortcut(
      intent: NewIncognitoTabIntent(),
      phrases: [
        "New Incognito tab in \(.applicationName)",
        "Open an Incognito tab in \(.applicationName)",
      ],
      shortTitle: "Incognito Tab",
      systemImageName: "eyes"
    )
    AppShortcut(
      intent: CreateTabIntent(),
      phrases: [
        "New tab in \(.applicationName)",
        "Open a new tab in \(.applicationName)",
      ],
      shortTitle: "New Tab",
      systemImageName: "plus.square.on.square"
    )
    if #available(iOS 27.0, *) {
      AppShortcut(
        intent: OpenSpaceIntent(),
        phrases: [
          "Open my \(\.$target) Space in \(.applicationName)",
          "Switch to my \(\.$target) Space in \(.applicationName)",
          "Show my \(\.$target) tabs in \(.applicationName)",
        ],
        shortTitle: "Open Space",
        systemImageName: "square.stack"
      )
      AppShortcut(
        intent: FindOnPageIntent(),
        phrases: [
          "Find on \(\.$tab) in \(.applicationName)",
          "Search \(\.$tab) in \(.applicationName)",
        ],
        shortTitle: "Find on Page",
        systemImageName: "doc.text.magnifyingglass"
      )
    }
    AppShortcut(
      intent: OpenMacTabsIntent(),
      phrases: [
        "Show my synced tabs in \(.applicationName)",
        "Open my synced tabs in \(.applicationName)",
      ],
      shortTitle: "Synced Tabs",
      systemImageName: "laptopcomputer"
    )
  }
}
