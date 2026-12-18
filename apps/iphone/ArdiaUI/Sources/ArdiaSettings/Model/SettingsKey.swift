import Foundation

nonisolated public enum SettingsValue: Hashable, Sendable {
  case bool(Bool)
  case number(Double)
  case text(String)
  case unset
}

nonisolated public enum SettingsKey: String, CaseIterable, Sendable {
  case autoArchiveInterval = "tabs.autoArchiveInterval"
  case deckGrid = "tabs.deckGrid"
  case nightShade = "browsing.nightShade"
  case swipeNavigation = "browsing.swipeNavigation"
  case appLinks = "browsing.appLinks"
  case pageBorder = "browsing.pageBorder"
  case pageCornerRadius = "browsing.pageCornerRadius"
  case searchSuggestions = "browsing.searchSuggestions"
  case searchEngine = "browsing.searchEngine"
  case collapseBottomBar = "settings.collapseBottomBar"
  case color = "settings.color"
  case customTheme = "settings.customTheme"
  case presetThemes = "settings.presetThemes"
  case barMatchesPage = "settings.barMatchesPage"
  case barTint = "settings.barTint"
  case tintNewTabMenu = "settings.tintNewTabMenu"
  case interfaceStyle = "settings.interfaceStyle"
  case schemeChoice = "settings.schemeChoice"
  case glassClarity = "settings.glassClarity"
  case keepsPlaying = "media.keepsPlaying"
  case autoPictureInPicture = "media.autoPictureInPicture"
  case miniPlayer = "media.miniPlayer"
  case miniPlayerEverySpace = "media.miniPlayerEverySpace"
  case mediaSkipSeconds = "media.skipSeconds"
  case clearDataOnExit = "privacy.clearDataOnExit"
  case blockingAds = "blocking.ads"
  case blockingTrackers = "blocking.trackers"
  case blockingCookieBanners = "blocking.cookieBanners"
  case pageSummaries = "pageSummaries.enabled"
  case telemetrySharing = "telemetry.sharing"

  public var defaultValue: SettingsValue {
    switch self {
    case .autoArchiveInterval: .text(TabArchiveInterval.day.rawValue)
    case .deckGrid: .bool(false)
    case .nightShade: .text(NightShadeMode.disabled.rawValue)
    case .swipeNavigation: .text(SwipeNavigation.screenEdges.rawValue)
    case .appLinks: .text(AppLinks.app.rawValue)
    case .pageBorder: .bool(true)
    case .pageCornerRadius: .number(16)
    case .searchSuggestions: .bool(true)
    case .searchEngine: .text("google")
    case .collapseBottomBar: .bool(true)
    case .color, .customTheme: .unset
    case .presetThemes: .text("{}")
    case .barMatchesPage: .bool(true)
    case .barTint: .text(BarTint.none.rawValue)
    case .tintNewTabMenu: .bool(false)
    case .interfaceStyle: .text(InterfaceStyle.glass.rawValue)
    case .schemeChoice: .text(SchemeChoice.matchMac.rawValue)
    case .glassClarity: .number(0.5)
    case .keepsPlaying, .autoPictureInPicture: .bool(true)
    case .miniPlayer: .bool(true)
    case .miniPlayerEverySpace: .bool(false)
    case .mediaSkipSeconds: .number(15)
    case .clearDataOnExit: .bool(false)
    case .blockingAds, .blockingTrackers, .blockingCookieBanners: .bool(true)
    case .pageSummaries: .bool(true)
    case .telemetrySharing: .bool(false)
    }
  }
}
