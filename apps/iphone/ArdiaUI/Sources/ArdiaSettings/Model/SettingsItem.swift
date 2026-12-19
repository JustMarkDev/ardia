import Foundation

nonisolated public enum SettingsItem: String, CaseIterable, Hashable, Sendable {
  case appLinks
  case swipeNavigation
  case collapseBottomBar
  case nightShade
  case pinchToSummarize
  case setUpAgain
  case lightOrDark
  case matchMyMac
  case glassClarity
  case matchBarToPage
  case barTint
  case tintNewTabMenu
  case tabView
  case archiveInactiveTabs
  case archivedTabs
  case exportTabs
  case searchSuggestions
  case blockAds
  case blockTrackers
  case blockCookieBanners
  case clearDataOnExit
  case anonymousStats
  case fillPasswords
  case offerToSavePasswords
  case keepPlaying
  case miniPlayer
  case popOutVideo
  case miniPlayerEverySpace
  case skipLength

  static let routePrefix = "setting:"

  private var entry: (page: SettingsPage, title: String, systemImage: String, tint: String, keywords: String) {
    switch self {
    case .appLinks: (.general, String(localized: "Open App Links In"), "link", "blue", "universal links apps")
    case .swipeNavigation: (.general, String(localized: "Swipe to Navigate"), "hand.draw.fill", "blue", "gestures back forward screen edges")
    case .collapseBottomBar: (.general, String(localized: "Collapse Bottom Bar"), "chevron.down.square.fill", "blue", "hide minimize toolbar address bar scrolling")
    case .nightShade: (.general, String(localized: "Night Shade"), "moon.fill", "indigo", "dim darken dark pages websites")
    case .pinchToSummarize: (.general, String(localized: "Pinch to Summarize"), "sparkles", "purple", "summary summaries")
    case .setUpAgain: (.general, String(localized: "Set Up Ardia Again"), "arrow.counterclockwise", "blue", "onboarding welcome")
    case .lightOrDark: (.appearance, String(localized: "Light or Dark"), "circle.lefthalf.filled", "indigo", "mode color scheme system")
    case .matchMyMac: (.appearance, String(localized: "Match My Mac"), "macbook", "blue", "color scheme")
    case .glassClarity: (.appearance, String(localized: "Glass Clarity"), "drop.halffull", "teal", "frosted clear transparency liquid")
    case .matchBarToPage: (.appearance, String(localized: "Match Bar to Page"), "paintbrush.fill", "indigo", "toolbar color website")
    case .barTint: (.appearance, String(localized: "Bar Tint"), "drop.fill", "teal", "toolbar color")
    case .tintNewTabMenu: (.appearance, String(localized: "Tint New Tab Menu"), "plus.circle.fill", "purple", "color start page")
    case .tabView: (.tabs, String(localized: "Tab View"), "square.stack.fill", "orange", "grid stack layout")
    case .archiveInactiveTabs: (.tabs, String(localized: "Archive Inactive Tabs"), "clock.arrow.circlepath", "orange", "close tabs after automatically old unused")
    case .archivedTabs: (.tabs, String(localized: "Archived Tabs"), "archivebox.fill", "orange", "closed restore")
    case .exportTabs: (.tabs, String(localized: "Export Open Tabs"), "square.and.arrow.up", "blue", "share save list")
    case .searchSuggestions: (.search, String(localized: "Search Engine Suggestions"), "text.magnifyingglass", "blue", "autocomplete")
    case .blockAds: (.privacy, String(localized: "Block Ads"), "hand.raised.fill", "red", "adblock ad blocker content blocking")
    case .blockTrackers: (.privacy, String(localized: "Block Trackers"), "eye.slash.fill", "purple", "tracking content blocking")
    case .blockCookieBanners: (.privacy, String(localized: "Block Cookie Banners"), "rectangle.slash.fill", "orange", "consent popups content blocking")
    case .clearDataOnExit: (.privacy, String(localized: "Clear Data on Exit"), "rectangle.portrait.and.arrow.right", "red", "delete history cookies cache close quit")
    case .anonymousStats: (.privacy, String(localized: "Anonymous Stats"), "chart.bar.fill", "blue", "share usage telemetry analytics")
    case .fillPasswords: (.passwords, String(localized: "Fill Passwords"), "key.fill", "blue", "autofill logins face ID passcode")
    case .offerToSavePasswords: (.passwords, String(localized: "Offer to Save Passwords"), "square.and.arrow.down.fill", "green", "logins never saved sites")
    case .keepPlaying: (.pictureInPicture, String(localized: "Keep Playing in the Background"), "play.fill", "green", "audio music video")
    case .miniPlayer: (.pictureInPicture, String(localized: "Mini Player"), "pip.fill", "green", "audio controls")
    case .popOutVideo: (.pictureInPicture, String(localized: "Pop Out Video When Switching Tabs"), "pip.enter", "green", "automatic PiP popout")
    case .miniPlayerEverySpace: (.pictureInPicture, String(localized: "Show in Every Space"), "square.stack.3d.up.fill", "purple", "mini player spaces")
    case .skipLength: (.pictureInPicture, String(localized: "Skip Length"), "forward.fill", "blue", "seconds forward back media")
    }
  }

  public var page: SettingsPage { entry.page }
  public var title: String { entry.title }
  var tile: (systemImage: String, tint: String) { (entry.systemImage, entry.tint) }
  var keywords: String { entry.keywords }

  @MainActor func isShown(in services: any SettingsServices) -> Bool {
    guard page.isOffered(services.offers) else { return false }
    return switch self {
    case .pinchToSummarize: services.offers.pinchToSummarize
    case .matchMyMac: services.sync.isEnabled
    case .glassClarity: services.choice(.interfaceStyle, as: InterfaceStyle.self) == .glass
    case .fillPasswords: services.passwords.supported
    case .offerToSavePasswords: services.passwords.supported && services.passwords.enabled
    case .popOutVideo: services.bool(.miniPlayer)
    case .miniPlayerEverySpace: services.offers.spacesSplit && services.bool(.miniPlayer)
    default: true
    }
  }
}
