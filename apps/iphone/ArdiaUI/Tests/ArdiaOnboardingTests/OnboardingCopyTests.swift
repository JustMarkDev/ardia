import Testing
@testable import ArdiaOnboarding

struct OnboardingCopyTests {
  @Test(arguments: [
    (ArchiveInterval.never, "Old tabs stay open until you close them."),
    (.oneHour, "Old tabs archive after 1 hour."),
    (.fourHours, "Old tabs archive after 4 hours."),
    (.twelveHours, "Old tabs archive after 12 hours."),
    (.day, "Old tabs archive after 1 day."),
    (.threeDays, "Old tabs archive after 3 days."),
    (.week, "Old tabs archive after 7 days."),
  ])
  func `archive tip names each interval`(interval: ArchiveInterval, tip: String) {
    #expect(interval.tip == tip)
    #expect(AllSetTips.tips(archive: interval).last == tip)
  }

  @Test func `archive defaults to one day`() {
    #expect(ArchiveInterval.standard == .day)
    #expect(InMemoryOnboardingSettings(offersDefaultBrowser: false).archiveInterval == .day)
  }

  @Test func `tips keep their order`() {
    #expect(AllSetTips.tips(archive: .never).prefix(3) == ["Tap + to search.", "Flick a tab up to close it.", "Swipe a page to go back."])
  }

  @Test func `sync subtitle follows the connection`() {
    #expect(SyncCopy.subtitle(connected: false) == "Your Mac’s tabs, right here. End-to-end encrypted.")
    #expect(SyncCopy.subtitle(connected: true) == "Your Mac’s tabs are here, end-to-end encrypted.")
  }

  @Test func `default browser steps are numbered`() {
    #expect(DefaultBrowserCopy.numbered() == ["1. Open Ardia in Settings", "2. Tap Default Browser App", "3. Select Ardia"])
  }

  @Test func `user facing copy has no em dashes or straight apostrophes`() {
    let copy = AllSetTips.tips(archive: .day) + DefaultBrowserCopy.steps + [SyncCopy.offer, SyncCopy.connected, DefaultBrowserCopy.title, DefaultBrowserCopy.subtitle]
    for line in copy {
      #expect(!line.contains("\u{2014}"))
      #expect(!line.contains("'"))
    }
  }
}
