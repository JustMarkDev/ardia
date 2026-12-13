import Foundation
import Testing
@testable import ArdiaSettings

@Suite struct SettingsStorageTests {
  @Test func unsetKeysReadTheirDefaults() {
    let storage = InMemorySettingsStorage()
    #expect(storage.choice(.autoArchiveInterval, as: TabArchiveInterval.self) == .day)
    #expect(storage.choice(.nightShade, as: NightShadeMode.self) == .disabled)
    #expect(storage.choice(.schemeChoice, as: SchemeChoice.self) == .matchMac)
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
  @Test func rootRowsFollowOffersInThreeGroups() {
    let all = SettingsRootRow.groups(SettingsOffers(experimental: true)).map { $0.map(\.page) }
    #expect(all == [[.general, .passwords, .tabs], [.appearance, .search, .pictureInPicture], [.siteSettings, .experimental]])
    #expect(SettingsRootRow.rows(SettingsOffers(experimental: true)).map(\.page) == all.flatMap(\.self))
    let bare = SettingsRootRow.groups(SettingsOffers(sync: false, pictureInPicture: false)).map { $0.map(\.page) }
    #expect(bare == [[.general, .tabs], [.appearance, .search], [.siteSettings]])
    #expect(SettingsPage.siteSettings.title == "Site Settings")
    #expect(SettingsPage(name: "notifications") == .notifications)
    #expect(NotificationsState().kinds(SettingsOffers(sync: false)) == [.downloads])
    #expect(NotificationsState().kinds(SettingsOffers()) == [.downloads, .macTabs])
  }

  @Test func pageNamesRoundTrip() {
    #expect(SettingsPage(name: "siteSettings") == .siteSettings)
    #expect(SettingsPage(name: "syncWords") == .syncWords)
    #expect(SettingsPage(name: "nope") == nil)
  }
}
