import ArdiaDesign
import ArdiaShell
import Foundation
import Testing
@testable import ArdiaSettings

@Suite struct SettingsStorageTests {
  @Test func unsetKeysReadTheirDefaults() {
    let storage = InMemorySettingsStorage()
    #expect(storage.choice(.autoArchiveInterval, as: TabArchiveInterval.self) == .day)
    #expect(storage.choice(.nightShade, as: NightShadeMode.self) == .disabled)
    #expect(storage.choice(.schemeChoice, as: SchemeChoice.self) == .system)
    #expect(storage.bool(.searchSuggestions))
    #expect(!storage.bool(.deckGrid))
    #expect(storage.number(.mediaSkipSeconds) == 15)
  }

  @Test func unknownStoredChoiceFallsBackToTheDefault() {
    let storage = InMemorySettingsStorage([.barTint: .text("rainbow"), .swipeNavigation: .number(3)])
    #expect(storage.choice(.barTint, as: BarTint.self) == BarTint.none)
    #expect(storage.choice(.swipeNavigation, as: SwipeNavigation.self) == .screenEdges)
  }

  @Test func writesUseTheCoreKeyNames() {
    let storage = InMemorySettingsStorage()
    storage.setChoice(.interfaceStyle, InterfaceStyle.classic)
    storage.setBool(.clearDataOnExit, true)
    #expect(storage.values[.interfaceStyle] == .text("classic"))
    #expect(storage.values[.clearDataOnExit] == .bool(true))
    #expect(SettingsKey.interfaceStyle.rawValue == "settings.interfaceStyle")
    #expect(SettingsKey.autoArchiveInterval.rawValue == "tabs.autoArchiveInterval")
  }

  @Test(arguments: [(0.0, "Frosted"), (0.37, "37%"), (0.5, "Standard"), (0.51, "51%"), (1.0, "Clear")])
  func clarityReadsTheStoredValueAsIs(stored: Double, expected: String) {
    let storage = InMemorySettingsStorage([.glassClarity: .number(stored)])
    #expect(SettingsCopy.clarityValue(storage.number(.glassClarity), locale: Locale(identifier: "en_US")) == expected)
    #expect(storage.writes.isEmpty)
  }

  @Test func unsetClarityReadsStandard() {
    #expect(SettingsCopy.clarityValue(InMemorySettingsStorage().number(.glassClarity), locale: Locale(identifier: "en_US")) == "Standard")
  }

  @Test func nonFiniteNumbersReadTheDefault() {
    let storage = InMemorySettingsStorage([.glassClarity: .number(.nan)])
    #expect(storage.number(.glassClarity) == 0.5)
  }
}

@Suite struct SettingsRoutesTests {
  @Test func rootRowsFollowOffersInOneList() {
    let all = SettingsRootRow.rows(SettingsOffers(experimental: true)).map(\.page)
    #expect(all == [.sync, .general, .appearance, .tabs, .search, .privacy, .passwords, .siteSettings, .pictureInPicture])
    let bare = SettingsRootRow.rows(SettingsOffers(sync: false, pictureInPicture: false)).map(\.page)
    #expect(bare == [.general, .appearance, .tabs, .search, .privacy, .siteSettings])
    #expect(SettingsPage.siteSettings.title == "Site Settings")
    #expect(SettingsPage(name: "notifications") == .notifications)
    #expect(SettingsPage(name: "privacy") == .privacy)
    #expect(NotificationsState().kinds(SettingsOffers(sync: false)) == [.downloads])
    #expect(NotificationsState().kinds(SettingsOffers()) == [.downloads, .macTabs])
  }

  @Test func searchFindsOfferedPagesAndPrefersTitleMatches() {
    let services = DemoSettingsServices()
    func results(_ query: String) -> [SettingsPage] {
      SettingsRootRow.rows(matching: query, in: services).map(\.page)
    }
    #expect(results("  ") == SettingsRootRow.rows(services.offers).map(\.page))
    #expect(results("  ENGINE  search ") == [.searchEngine, .search, .search])
    #expect(results("google") == [.searchEngine])
    #expect(results("site searches") == [.siteSearches])
    #expect(results("clear history") == [.clearData, .privacy])
    #expect(results("glass clarity") == [.appearance])
    #expect(results("recovery phrase") == [.syncWords])
    #expect(results("sync QR code") == [.syncConnect])
    #expect(results("about licenses") == [.licenses])
    #expect(results("filter lists easylist") == [.filterList("easylist")])
    let index = SettingsSearchIndex(services: services)
    #expect(index.suggestions(for: "settings search engine").first?.page == "searchEngine")
    #expect(index.suggestions(for: "easylist").first?.page.flatMap(SettingsPage.init(name:)) == .filterList("easylist"))
    #expect(SettingsPage.syncWords.parents == [.sync, .syncConnect])
    services.sync = SyncSummary(isEnabled: true)
    #expect(results("recovery phrase").isEmpty)
    #expect(results("theme").isEmpty)
    services.themes = FakeThemes()
    #expect(results("theme") == [.theme])
    services.offers = SettingsOffers(sync: false, pictureInPicture: false, defaultBrowser: false, appIcons: false)
    for query in ["sync", "password", "pip", "default browser", "app icon", "summarize"] {
      #expect(results(query).isEmpty)
    }
  }

  @Test func globalBrowsingSearchUsesGeneralAndSitePermissionsStaySeparate() {
    let index = SettingsSearchIndex(services: DemoSettingsServices())
    #expect(index.matches("block trackers").map(\.page) == [.privacy])
    #expect(index.matches("swipe to navigate").map(\.page) == [.general])
    #expect(index.matches("camera permissions").map(\.page) == [.siteSettings])
    #expect(SettingsPage.siteSettings.parents.isEmpty)
    #expect(SettingsPage.airTraffic.parents == [.general])
    #expect(index.suggestions(for: "privacy filter lists").first?.page == "filterLists")
    #expect(index.suggestions(for: "trusted sites").first?.path == "Settings › Privacy")
    #expect(index.suggestions(for: "easylist").first?.path == "Settings › Privacy › Filter Lists")
    #expect(SettingsPage.myFilters.parents == [.privacy, .filterLists])
  }

  @Test func pageNamesRoundTrip() {
    #expect(SettingsPage(name: "siteSettings") == .siteSettings)
    #expect(SettingsPage(name: "syncWords") == .syncWords)
    #expect(SettingsPage(name: "nope") == nil)
  }
}

struct FakeThemes: ThemeMaker {
  static let forcedDark = "#111111"
  static let flipped = "#222222"

  static func theme(_ json: String, dark: Bool = false) -> SavedTheme {
    let shown = json == forcedDark || (json == flipped ? !dark : dark)
    let backdrop = [RGB(hexString: json), dark ? RGB.black : RGB.white].compactMap(\.self)
    return SavedTheme(
      json: json, accent: json, palette: [json], shownDark: shown,
      drawing: ThemeDrawing(
        under: .white, ramp: backdrop, overlay: nil, overlayAlpha: 0, angle: 135, layerAlpha: 1, texture: nil, grainAlpha: 0))
  }

  static func table(_ presets: String?) -> [String: String] {
    presets.flatMap { $0.data(using: .utf8) }.flatMap { try? JSONDecoder().decode([String: String].self, from: $0) } ?? [:]
  }

  func own(color: String?, custom: String?, presets: String?, dark: Bool) -> SavedTheme? {
    guard let color else { return nil }
    if color == ThemeChoice.custom { return custom.map { Self.theme($0, dark: dark) } }
    return preset(color, in: presets, dark: dark)
  }

  func read(_ json: String, dark: Bool) -> SavedTheme? { Self.theme(json, dark: dark) }

  func preset(_ color: String, in presets: String?, dark: Bool) -> SavedTheme? { Self.table(presets)[color].map { Self.theme($0, dark: dark) } }
  func starting(swatch: String, dark: Bool) -> SavedTheme? { Self.theme(swatch) }
  func edit(_ json: String, _ change: ThemeChange, dark: Bool) -> SavedTheme? { Self.theme(json) }

  func presets(_ presets: String?, setting color: String, to theme: String?) -> String? {
    var table = Self.table(presets)
    table[color] = theme
    return (try? JSONEncoder().encode(table)).flatMap { String(data: $0, encoding: .utf8) }
  }
}

@Suite struct ThemeChoiceTests {
  func services(_ values: [SettingsKey: SettingsValue] = [:], syncing: Bool = false) -> DemoSettingsServices {
    let services = DemoSettingsServices(storage: InMemorySettingsStorage(values))
    services.themes = FakeThemes()
    if syncing { services.sync.isEnabled = true }
    return services
  }

  @Test func ownChoiceWinsAndUnsetFollowsTheMacOnlyWhileSyncing() {
    #expect(services().chosenLook(syncEnabled: true) == nil)
    #expect(services().chosenLook(syncEnabled: false) == .defaultLook)
    #expect(services([.color: .text("green")]).chosenLook(syncEnabled: true) == SpaceLook(preset: .green))
    #expect(services([.color: .text("custom")]).chosenLook(syncEnabled: true) == .defaultLook)
    let custom = services([.color: .text("custom"), .customTheme: .text("#E6334D")]).chosenLook(syncEnabled: true)
    #expect(custom?.swatch == RGB(hexString: "#E6334D").map { SpaceLook(custom: $0).swatch })
    #expect(custom?.theme(dark: false)?.ramp == [RGB(hexString: "#E6334D"), .white].compactMap(\.self))
    #expect(custom?.theme(dark: true)?.ramp == [RGB(hexString: "#E6334D"), .black].compactMap(\.self))
    #expect(custom?.themeJSON == "#E6334D")
    let flipped = services([.color: .text("custom"), .customTheme: .text(FakeThemes.flipped)]).chosenLook(syncEnabled: false)
    #expect(flipped?.theme(dark: true)?.ramp.last == .white)
    #expect(flipped?.theme(dark: false)?.ramp.last == .black)
    let edited = services([.color: .text("blue"), .presetThemes: .text(##"{"blue":"#1A4DCC"}"##)])
    #expect(edited.chosenLook(syncEnabled: false)?.theme(dark: false)?.ramp.first == RGB(hexString: "#1A4DCC"))
    #expect(edited.chosenLook(syncEnabled: false)?.preset == .blue)
  }

  @Test func lightOrDarkAndAThemeModeDecideTheScheme() {
    #expect(services().appliedDark(syncEnabled: false, macAppearance: "dark") == nil)
    #expect(services().appliedDark(syncEnabled: true, macAppearance: "dark") == nil)
    #expect(services([.schemeChoice: .text("matchMac")]).appliedDark(syncEnabled: false, macAppearance: "dark") == nil)
    #expect(services([.schemeChoice: .text("matchMac")]).appliedDark(syncEnabled: true, macAppearance: "dark") == true)
    #expect(services([.schemeChoice: .text("matchMac")]).appliedDark(syncEnabled: true, macAppearance: "auto") == nil)
    #expect(services([.schemeChoice: .text("light")]).appliedDark(syncEnabled: true, macAppearance: "dark") == false)
    #expect(services([.schemeChoice: .text("dark")]).appliedDark(syncEnabled: false, macAppearance: nil) == true)
    #expect(services([.schemeChoice: .text("system")]).appliedDark(syncEnabled: true, macAppearance: "dark") == nil)
    #expect(services([.color: .text("custom"), .customTheme: .text("#E6334D")]).appliedDark(syncEnabled: false, macAppearance: nil) == nil)
    let forced = services([.color: .text("custom"), .customTheme: .text(FakeThemes.forcedDark), .schemeChoice: .text("light")])
    #expect(forced.appliedDark(syncEnabled: false, macAppearance: nil) == true)
    forced.set(.schemeChoice, to: .text("system"))
    #expect(forced.appliedDark(syncEnabled: false, macAppearance: nil) == true)
    #expect(forced.chosenDark(syncEnabled: false, macAppearance: nil) == nil)
    let mac = { (dark: Bool) in FakeThemes.theme(FakeThemes.forcedDark, dark: dark) }
    #expect(services([.schemeChoice: .text("matchMac")]).appliedDark(syncEnabled: true, macAppearance: nil, macTheme: mac) == true)
    #expect(services([.schemeChoice: .text("matchMac")]).appliedDark(syncEnabled: false, macAppearance: nil, macTheme: mac) == nil)
    #expect(services([.color: .text("blue")]).appliedDark(syncEnabled: true, macAppearance: nil, macTheme: mac) == nil)
  }

  @Test func editsWriteWhatExpoWrites() {
    let shown = SpaceLook(preset: .orange)
    let matching = services(syncing: true)
    matching.saveTheme("#123456", for: "orange")
    matching.resetPresetTheme(.orange)
    #expect(matching.value(.color) == .unset && matching.value(.presetThemes) == .unset)
    let own = services()
    #expect(own.editedChoice(shown: shown) == "orange")
    own.saveTheme("#123456", for: own.editedChoice(shown: shown))
    #expect(own.text(.color) == "orange")
    #expect(own.editedPreset(.orange)?.json == "#123456")
    #expect(own.selectedSwatch(shown: shown) == "orange")
    own.resetPresetTheme(.orange)
    #expect(own.editedPreset(.orange) == nil)
    own.chooseCustomTheme(shown: shown)
    #expect(own.text(.color) == "custom" && own.text(.customTheme) == shown.swatch.hexString)
    own.saveTheme("#654321", for: "plum")
    #expect(own.text(.customTheme) == "#654321" && own.text(.color) == "custom")
    own.chooseCustomTheme(shown: shown)
    #expect(own.text(.customTheme) == "#654321")
    own.matchMyMac(true, shown: shown)
    #expect(own.value(.color) == .unset && own.themeLocked == false)
    own.matchMyMac(false, shown: shown)
    #expect(own.text(.color) == "orange")
  }

  @Test func customAndStopMatchingKeepTheShownTheme() {
    let edited = SpaceLook(custom: .white, light: nil, dark: nil, json: "#1A4DCC", preset: .blue)
    let fresh = services()
    fresh.chooseCustomTheme(shown: edited)
    #expect(fresh.text(.customTheme) == "#1A4DCC" && fresh.text(.color) == "custom")
    let mac = SpaceLook(custom: .white, light: nil, dark: nil, json: "#E6334D")
    let matching = services(syncing: true)
    matching.stopMatching(shown: mac)
    #expect(matching.text(.customTheme) == "#E6334D" && matching.text(.color) == "custom")
    let kept = services([.customTheme: .text("#654321")], syncing: true)
    kept.stopMatching(shown: mac)
    #expect(kept.text(.customTheme) == "#654321" && kept.text(.color) == "custom")
    let plain = services(syncing: true)
    plain.stopMatching(shown: SpaceLook(custom: .white))
    #expect(plain.text(.color) == "plum")
    #expect(plain.startingTheme(shown: mac, dark: false)?.json == "#E6334D")
  }
}
