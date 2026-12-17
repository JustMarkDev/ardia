import Foundation

nonisolated public enum SettingsPage: Hashable, Sendable {
  case general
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

  public init?(name: String) {
    switch name {
    case "general": self = .general
    case "tabs": self = .tabs
    case "pictureInPicture": self = .pictureInPicture
    case "search": self = .search
    case "searchEngine": self = .searchEngine
    case "siteSearches": self = .siteSearches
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
  var keywords = ""

  public var id: SettingsPage { page }
  var title: String { page == .sync ? String(localized: "Sync With Mac") : page.title }

  public static func rows(_ offers: SettingsOffers) -> [SettingsRootRow] {
    [
      SettingsRootRow(page: .sync, systemImage: "macbook.and.iphone", tint: "blue", keywords: "connect pair devices folder recovery phrase QR code"),
      SettingsRootRow(page: .general, systemImage: "gearshape.fill", tint: "neutral", keywords: "open app links privacy clear data on exit share anonymous usage stats set up again"),
      SettingsRootRow(page: .passwords, systemImage: "key.fill", tint: "green", keywords: "autofill save logins face ID"),
      SettingsRootRow(page: .tabs, systemImage: "square.on.square.fill", tint: "orange", keywords: "tab view grid stack archive inactive archived export open"),
      SettingsRootRow(page: .appearance, systemImage: "circle.lefthalf.filled", tint: "indigo", keywords: "color light dark mode interface style glass clarity bar tint start page"),
      SettingsRootRow(page: .search, systemImage: "magnifyingglass", tint: "blue", keywords: "engine suggestions"),
      SettingsRootRow(page: .pictureInPicture, systemImage: "pip.fill", tint: "green", keywords: "PiP video keep playing in the background mini player skip length"),
      SettingsRootRow(page: .siteSettings, systemImage: "globe", tint: "teal", keywords: "content blocking adblock ads trackers cookie banners permissions camera microphone location night shade swipe navigate collapse bottom bar"),
      SettingsRootRow(page: .airTraffic, systemImage: "airplane", tint: "deepBlue", keywords: "links rules spaces incognito"),
      SettingsRootRow(page: .experimental, systemImage: "sparkles", tint: "purple", keywords: offers.pinchToSummarize ? "pinch to summarize summary" : ""),
    ].filter { $0.page.isOffered(offers) }
  }

  @MainActor static func rows(matching query: String, in services: any SettingsServices) -> [SettingsRootRow] {
    let offers = services.offers
    let home = rows(offers)
    let terms = query.split(whereSeparator: \.isWhitespace).map(String.init)
    guard !terms.isEmpty else { return home }

    let engines = services.syncedEngine ?? services.engines.map(\.name).joined(separator: " ")
    let nested = [
      SettingsRootRow(page: .defaultBrowser, systemImage: "safari.fill", tint: "blue"),
      SettingsRootRow(page: .notifications, systemImage: "bell.fill", tint: "red", keywords: "alerts downloads"),
      SettingsRootRow(page: .clearData, systemImage: "trash.fill", tint: "red", keywords: "privacy delete history cookies cache archived tabs"),
      SettingsRootRow(page: .whatsSent, systemImage: "hand.raised.fill", tint: "blue", keywords: "privacy telemetry anonymous usage stats analytics"),
      SettingsRootRow(page: .about, systemImage: "info.circle.fill", tint: "neutral", keywords: "version build release notes source code"),
      SettingsRootRow(page: .licenses, systemImage: "doc.text.fill", tint: "neutral"),
      SettingsRootRow(page: .theme, systemImage: "paintpalette.fill", tint: "indigo", keywords: "edit colors"),
      SettingsRootRow(page: .appIcon, systemImage: "app.fill", tint: "indigo"),
      SettingsRootRow(page: .searchEngine, systemImage: "magnifyingglass", tint: "blue", keywords: engines),
      SettingsRootRow(page: .siteSearches, systemImage: "globe", tint: "blue", keywords: "custom shortcuts keywords"),
      SettingsRootRow(page: .filterLists, systemImage: "line.3.horizontal.decrease.circle.fill", tint: "teal", keywords: "content blockers"),
      SettingsRootRow(page: .trustedSites, systemImage: "checkmark.shield.fill", tint: "green", keywords: "exceptions allowlist"),
      SettingsRootRow(page: .myFilters, systemImage: "text.badge.checkmark", tint: "teal", keywords: "custom rules"),
    ].filter { $0.page.isOffered(offers) && ($0.page != .theme || services.themes != nil) }

    var titles: [SettingsRootRow] = []
    var related: [SettingsRootRow] = []
    for row in home + nested {
      let title = row.title
      if terms.allSatisfy({ title.localizedStandardContains($0) }) {
        titles.append(row)
      } else if terms.allSatisfy({ title.localizedStandardContains($0) || row.keywords.localizedStandardContains($0) }) {
        related.append(row)
      }
    }
    return titles + related
  }
}
