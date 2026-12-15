import Foundation

nonisolated public enum SettingsPage: Hashable, Sendable {
  case general
  case tabs
  case pictureInPicture
  case search
  case searchEngine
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

  public init?(name: String) {
    switch name {
    case "general": self = .general
    case "tabs": self = .tabs
    case "pictureInPicture": self = .pictureInPicture
    case "search": self = .search
    case "searchEngine": self = .searchEngine
    case "experimental": self = .experimental
    case "appearance": self = .appearance
    case "appIcon": self = .appIcon
    case "theme": self = .theme
    case "siteSettings": self = .siteSettings
    case "filterLists": self = .filterLists
    case "trustedSites": self = .trustedSites
    case "myFilters": self = .myFilters
    case "clearData": self = .clearData
    case "sync": self = .sync
    case "syncConnect": self = .syncConnect
    case "syncWords": self = .syncWords
    case "defaultBrowser": self = .defaultBrowser
    case "passwords": self = .passwords
    case "about": self = .about
    case "licenses": self = .licenses
    case "whatsSent": self = .whatsSent
    case "notifications": self = .notifications
    case "airTraffic": self = .airTraffic
    default: return nil
    }
  }

  public var title: String {
    switch self {
    case .general: String(localized: "General")
    case .tabs: String(localized: "Tabs")
    case .pictureInPicture: String(localized: "Picture in Picture")
    case .search: String(localized: "Search")
    case .searchEngine: String(localized: "Search Engine")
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
  public var systemImage: String
  public var tint: String

  public var id: SettingsPage { page }

  public static func groups(_ offers: SettingsOffers) -> [[SettingsRootRow]] {
    [
      [
        SettingsRootRow(page: .general, systemImage: "gearshape.fill", tint: "neutral"),
        SettingsRootRow(page: .passwords, systemImage: "key.fill", tint: "green"),
        SettingsRootRow(page: .tabs, systemImage: "square.on.square.fill", tint: "orange"),
      ],
      [
        SettingsRootRow(page: .appearance, systemImage: "circle.lefthalf.filled", tint: "indigo"),
        SettingsRootRow(page: .search, systemImage: "magnifyingglass", tint: "blue"),
        SettingsRootRow(page: .pictureInPicture, systemImage: "pip.fill", tint: "green"),
      ],
      [
        SettingsRootRow(page: .siteSettings, systemImage: "globe", tint: "teal"),
        SettingsRootRow(page: .airTraffic, systemImage: "airplane", tint: "deepBlue"),
        SettingsRootRow(page: .experimental, systemImage: "sparkles", tint: "purple"),
      ],
    ]
    .map { group in group.filter { $0.page.isOffered(offers) } }
    .filter { !$0.isEmpty }
  }

  public static func rows(_ offers: SettingsOffers) -> [SettingsRootRow] {
    groups(offers).flatMap(\.self)
  }
}
