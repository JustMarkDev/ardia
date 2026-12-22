import ArdiaShell
import Foundation
import Testing
@testable import ArdiaSettings

extension SettingsKey {
  fileprivate var rawName: String { String(describing: self) }
}

@Suite struct SettingsItemTests {
  static let unindexedControls: [String: Int] = [
    "AirTrafficPage.swift": 3,
    "AppearancePage.swift": 1,
    "NotificationsPage.swift": 1,
    "PanePages.swift": 1,
    "SitePages.swift": 13,
    "ThemePage.swift": 2,
  ]

  static func pageSources() throws -> [String: String] {
    let pages = URL(filePath: #filePath)
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
      .appending(path: "Sources/ArdiaSettings/Pages")
    var sources: [String: String] = [:]
    for url in try FileManager.default.contentsOfDirectory(at: pages, includingPropertiesForKeys: nil) where url.pathExtension == "swift" {
      sources[url.lastPathComponent] = try String(contentsOf: url, encoding: .utf8)
    }
    return sources
  }

  func routes(_ query: String, in services: DemoSettingsServices = DemoSettingsServices()) -> [String] {
    SettingsRootRow.rows(matching: query, in: services).map(\.route)
  }

  @Test func everyToggleAndPickerOnAPageIsADeclaredSetting() throws {
    let sources = try Self.pageSources()
    #expect(!sources.isEmpty)
    let control = try NSRegularExpression(pattern: #"(?<![A-Za-z])(?:Toggle|Picker)\("#)
    var found: [String: Int] = [:]
    for (name, text) in sources {
      let count = control.numberOfMatches(in: text, range: NSRange(text.startIndex..., in: text))
      if count > 0 { found[name] = count }
    }
    #expect(found == Self.unindexedControls, "Use SettingToggle or SettingPicker with a SettingsItem so Settings search can find the row")
    let all = sources.values.joined(separator: "\n")
    for item in SettingsItem.allCases {
      #expect(all.contains("(.\(item.rawValue)") || all.contains("SettingsItem.\(item.rawValue)"), "\(item.rawValue) is indexed but no page shows it")
    }
  }

  static let unreadSettings: Set<SettingsKey> = [.barMatchesPage, .barTint, .collapseBottomBar, .swipeNavigation, .tintNewTabMenu]

  static let readByTheCore: [SettingsKey: String] = [.clearDataOnExit: "\\.beginLeaving\\("]

  @Test func everySettingOnAPageIsReadOutsideSettings() throws {
    let iphone = URL(filePath: #filePath)
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    let shown = try Self.pageSources().values.joined(separator: "\n")
    var readers = ""
    for folder in ["App", "ArdiaRuntime/Sources", "ArdiaUI/Sources"] {
      let files = try #require(FileManager.default.enumerator(at: iphone.appending(path: folder), includingPropertiesForKeys: nil))
      for case let file as URL in files where file.pathExtension == "swift" && !file.path().contains("/ArdiaSettings/") {
        readers += try String(contentsOf: file, encoding: .utf8)
      }
    }
    let unread = SettingsKey.allCases.filter { key in
      shown.range(of: "inding\\(\\.\(key.rawName)\\b", options: .regularExpression) != nil
        && readers.range(of: Self.readByTheCore[key] ?? "\\.\(key.rawName)\\b", options: .regularExpression) == nil
    }
    #expect(Set(unread) == Self.unreadSettings, "A switch on a page must change something: read the setting outside ArdiaSettings")
  }

  @Test func searchFindsASettingByNameWithItsPath() throws {
    #expect(routes("block ads") == ["setting:blockAds"])
    #expect(routes("skip length") == ["setting:skipLength"])
    #expect(routes("close tabs after") == ["setting:archiveInactiveTabs"])
    #expect(routes("privacy trackers") == ["setting:blockTrackers"])
    #expect(routes("privacy").first == "privacy")
    #expect(routes("privacy").allSatisfy { !$0.hasPrefix(SettingsItem.routePrefix) })
    let row = try #require(SettingsRootRow.rows(matching: "Block Ads", in: DemoSettingsServices()).first)
    #expect(row.title == "Block Ads")
    #expect(row.path == "Settings › Privacy")
    #expect(row.page == .privacy)
    let suggestion = try #require(SettingsSearchIndex(services: DemoSettingsServices()).suggestions(for: "block ads").first)
    #expect(suggestion.page == "setting:blockAds")
    #expect(suggestion.title == "Block Ads")
    #expect(suggestion.path == "Settings › Privacy")
  }

  @Test func exactNamesRankAboveOtherTitlesAndTitlesAboveKeywords() {
    #expect(routes("night shade") == ["setting:nightShade", "siteSettings"])
    #expect(routes("mini player") == ["setting:miniPlayer"])
    #expect(routes("tabs").prefix(2) == ["tabs", "setting:archiveInactiveTabs"])
    #expect(routes("block").filter { !$0.hasPrefix("filterList:") } == ["setting:blockAds", "setting:blockTrackers", "setting:blockCookieBanners", "privacy", "filterLists"])
    #expect(routes("glass") == ["setting:glassClarity", "appearance"])
  }

  @Test func hiddenSettingsNeverMatch() {
    let services = DemoSettingsServices()
    #expect(routes("pinch to summarize", in: services).isEmpty)
    #expect(routes("match my mac", in: services).isEmpty)
    #expect(routes("offer to save", in: services).isEmpty)
    #expect(routes("show in every space", in: services).isEmpty)
    services.offers.pinchToSummarize = true
    services.offers.spacesSplit = true
    services.sync.isEnabled = true
    services.passwords.enabled = true
    #expect(routes("pinch to summarize", in: services) == ["setting:pinchToSummarize"])
    #expect(routes("match my mac", in: services) == ["setting:matchMyMac"])
    #expect(routes("offer to save", in: services) == ["setting:offerToSavePasswords"])
    #expect(routes("show in every space", in: services) == ["setting:miniPlayerEverySpace"])
    services.setBool(.miniPlayer, false)
    #expect(routes("show in every space", in: services).isEmpty)
    #expect(routes("pop out video", in: services).isEmpty)
    services.setChoice(.interfaceStyle, InterfaceStyle.classic)
    #expect(routes("glass clarity", in: services).isEmpty)
    services.passwords.supported = false
    #expect(routes("fill passwords", in: services).isEmpty)
    services.offers = SettingsOffers(sync: false, pictureInPicture: false)
    for item in SettingsItem.allCases where [.passwords, .pictureInPicture].contains(item.page) {
      #expect(!item.isShown(in: services))
      #expect(routes(item.title, in: services).allSatisfy { !$0.hasPrefix(SettingsItem.routePrefix) })
    }
  }

  @Test func settingRoutesOpenTheirPage() {
    for item in SettingsItem.allCases {
      let row = SettingsRootRow(route: SettingsRootRow(item).route)
      #expect(row?.item == item)
      #expect(row?.page == item.page)
      #expect(SettingsRootRow.rows(SettingsOffers(pinchToSummarize: true)).contains { $0.page == item.page })
    }
    #expect(SettingsRootRow(route: "setting:nope") == nil)
    #expect(SettingsRootRow(route: "nope") == nil)
    #expect(SettingsRootRow(route: "filterList:easylist")?.page == .filterList("easylist"))
    #expect(SettingsRootRow(route: "privacy")?.item == nil)
    let routes = SettingsSearchIndex(services: DemoSettingsServices()).matches("b").map(\.route)
    #expect(Set(routes).count == routes.count)
    #expect(Set(SettingsItem.allCases.map(\.title)).count == SettingsItem.allCases.count)
  }
}
