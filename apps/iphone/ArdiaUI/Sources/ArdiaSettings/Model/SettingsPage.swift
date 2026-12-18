import Foundation

nonisolated public enum SettingsPage: Hashable, Sendable {
  case general
  case privacy
  case tabs
  case pictureInPicture
  case search
  case searchEngine
  case siteSearches
  case experimental
  case appearance
  case appIcon
  case theme
  case siteSettings
  case filterLists
  case filterList(String)
  case trustedSites
  case myFilters
  case clearData
  case sync
  case syncConnect
  case syncWords
  case defaultBrowser
  case passwords
  case about
  case licenses
  case whatsSent
  case notifications
  case airTraffic

  private static let named: [String: SettingsPage] = [
    "general": .general,
    "privacy": .privacy,
    "tabs": .tabs,
    "pictureInPicture": .pictureInPicture,
    "search": .search,
    "searchEngine": .searchEngine,
    "siteSearches": .siteSearches,
    "experimental": .experimental,
    "appearance": .appearance,
    "appIcon": .appIcon,
    "theme": .theme,
    "siteSettings": .siteSettings,
    "filterLists": .filterLists,
    "trustedSites": .trustedSites,
    "myFilters": .myFilters,
    "clearData": .clearData,
    "sync": .sync,
    "syncConnect": .syncConnect,
    "syncWords": .syncWords,
    "defaultBrowser": .defaultBrowser,
    "passwords": .passwords,
    "about": .about,
    "licenses": .licenses,
    "whatsSent": .whatsSent,
    "notifications": .notifications,
    "airTraffic": .airTraffic,
  ]

  public init?(name: String) {
    if let page = Self.named[name] {
      self = page
    } else if name.hasPrefix("filterList:"), name.count > "filterList:".count {
      self = .filterList(String(name.dropFirst("filterList:".count)))
    } else {
      return nil
    }
  }

  var routeName: String? {
    if case .filterList(let id) = self { return "filterList:" + id }
    return Self.named.first { $0.value == self }?.key
  }

  var parents: [SettingsPage] {
    switch self {
    case .defaultBrowser, .notifications, .airTraffic, .about: [.general]
    case .filterLists, .trustedSites, .clearData, .whatsSent: [.privacy]
    case .myFilters, .filterList: [.privacy, .filterLists]
    case .licenses: [.general, .about]
    case .appIcon, .theme: [.appearance]
    case .searchEngine, .siteSearches: [.search]
    case .syncConnect: [.sync]
    case .syncWords: [.sync, .syncConnect]
    default: []
    }
  }

  public var title: String {
    switch self {
    case .general: String(localized: "General")
    case .privacy: String(localized: "Privacy")
    case .tabs: String(localized: "Tabs")
    case .pictureInPicture: String(localized: "Picture in Picture")
    case .search: String(localized: "Search")
    case .searchEngine: String(localized: "Search Engine")
    case .siteSearches: SiteSearchCopy.title
    case .experimental: String(localized: "Experimental")
    case .appearance: String(localized: "Appearance")
    case .appIcon: String(localized: "App Icon")
    case .theme: String(localized: "Theme")
    case .siteSettings: String(localized: "Site Settings")
    case .filterLists: String(localized: "Filter Lists")
    case .filterList: String(localized: "Filter List")
    case .trustedSites: String(localized: "Trusted Sites")
    case .myFilters: String(localized: "My Filters")
    case .clearData: String(localized: "Clear Browsing Data")
    case .sync: String(localized: "Sync")
    case .syncConnect: String(localized: "Connect to Your Mac")
    case .syncWords: String(localized: "Recovery Phrase")
    case .defaultBrowser: String(localized: "Default Browser")
    case .passwords: String(localized: "Passwords")
    case .about: String(localized: "About Ardia")
    case .licenses: String(localized: "Open Source Licenses")
    case .whatsSent: String(localized: "What’s Sent")
    case .notifications: String(localized: "Notifications")
    case .airTraffic: String(localized: "Air Traffic Control")
    }
  }

  var tile: (systemImage: String, tint: String) {
    switch self {
    case .sync: ("macbook.and.iphone", "blue")
    case .general: ("gearshape.fill", "neutral")
    case .privacy: ("hand.raised.fill", "blue")
    case .passwords: ("key.fill", "green")
    case .tabs: ("square.on.square.fill", "orange")
    case .appearance: ("circle.lefthalf.filled", "indigo")
    case .search: ("magnifyingglass", "blue")
    case .pictureInPicture: ("pip.fill", "green")
    case .siteSettings: ("globe", "teal")
    case .airTraffic: ("airplane", "deepBlue")
    case .experimental: ("sparkles", "purple")
    case .defaultBrowser: ("safari.fill", "blue")
    case .notifications: ("bell.fill", "red")
    case .clearData: ("trash.fill", "red")
    case .whatsSent: ("hand.raised.fill", "blue")
    case .about: ("info.circle.fill", "neutral")
    case .licenses: ("doc.text.fill", "neutral")
    case .theme: ("paintpalette.fill", "indigo")
    case .appIcon: ("square.grid.2x2.fill", "indigo")
    case .searchEngine: ("magnifyingglass", "blue")
    case .siteSearches: ("globe", "blue")
    case .filterLists: ("line.3.horizontal.decrease.circle.fill", "teal")
    case .trustedSites: ("checkmark.shield.fill", "green")
    case .myFilters: ("text.badge.checkmark", "teal")
    case .syncConnect: ("qrcode.viewfinder", "blue")
    case .syncWords: ("key.fill", "blue")
    case .filterList: ("shield.lefthalf.filled", "teal")
    }
  }

  public func isOffered(_ offers: SettingsOffers) -> Bool {
    switch self {
    case .sync, .syncConnect, .syncWords: offers.sync
    case .passwords: offers.sync && offers.passwords
    case .pictureInPicture: offers.pictureInPicture
    case .experimental: offers.experimental || offers.pinchToSummarize
    case .appIcon: offers.appIcons
    case .defaultBrowser: offers.defaultBrowser || offers.isDefaultBrowser
    default: true
    }
  }
}

nonisolated public struct SettingsRootRow: Hashable, Sendable, Identifiable {
  public var page: SettingsPage
  public var systemImage: String { page.tile.systemImage }
  public var tint: String { page.tile.tint }
  var keywords = ""
  var label: String?
  var path: String {
    ([String(localized: "Settings")] + page.parents.map(\.title)).joined(separator: " › ")
  }

  public var id: SettingsPage { page }
  var title: String { label ?? (page == .sync ? String(localized: "Sync With Mac") : page.title) }

  public static func rows(_ offers: SettingsOffers) -> [SettingsRootRow] {
    [
      SettingsRootRow(page: .sync, keywords: "devices folder name iCloud Drive stop syncing"),
      SettingsRootRow(page: .general, keywords: "open app links in browsing night shade swipe to navigate collapse bottom bar set up Ardia again" + (offers.pinchToSummarize ? " pinch to summarize summary" : "")),
      SettingsRootRow(page: .appearance, keywords: "color light dark mode interface style glass clarity classic match bar to page tint new tab menu start page"),
      SettingsRootRow(page: .tabs, keywords: "tab view grid stack archive inactive archived export open"),
      SettingsRootRow(page: .search, keywords: "engine suggestions"),
      SettingsRootRow(page: .privacy, keywords: "content blocking blockers adblock ads trackers cookie banners clear data on exit share anonymous usage stats"),
      SettingsRootRow(page: .passwords, keywords: "autofill fill save logins face ID passcode never saved sites"),
      SettingsRootRow(page: .siteSettings, keywords: "websites domains per site permissions camera microphone location zoom desktop mode"),
      SettingsRootRow(page: .pictureInPicture, keywords: "PiP automatic pop out popout video when switching tabs keep playing in the background mini player skip length"),
    ].filter { $0.page.isOffered(offers) }
  }

  @MainActor static func rows(matching query: String, in services: any SettingsServices) -> [SettingsRootRow] {
    guard !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return rows(services.offers) }
    return SettingsSearchIndex(services: services, includeCustomLists: true).matches(query)
  }
}
