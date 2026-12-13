@testable import ArdiaSystem
import Foundation
import Testing
import UserNotifications

struct NotificationContentTests {
  let id = UUID()

  @Test func anIncognitoDownloadNamesNothingAboutTheFile() {
    let draft = SystemNotices.download(id: id, name: "secret-report.pdf", isPrivate: true)
    let content = draft.content()
    let shown = [content.title, content.subtitle, content.body] + content.userInfo.values.compactMap { $0 as? String }
    #expect(!shown.contains { $0.contains("secret") })
    #expect(content.body.isEmpty)
    #expect(content.userInfo.count == 1)
    #expect(content.userInfo[SystemNotices.downloadKey] as? String == id.uuidString.lowercased())
  }

  @Test func aDownloadShowsItsCleanedNameInTheDownloadsThread() {
    let content = SystemNotices.download(id: id, name: "  Report\u{202E}fdp.exe\nline ", isPrivate: false).content()
    #expect(!content.body.contains("\u{202E}"))
    #expect(!content.body.contains("\n"))
    #expect(content.body.hasPrefix("Report"))
    #expect(content.threadIdentifier == SystemNotices.downloadsThread)
    #expect(content.categoryIdentifier == NotificationDraft.Category.download.rawValue)
    #expect(content.filterCriteria == SystemNotices.downloadsThread)
    #expect(content.interruptionLevel == .active)
  }

  @Test func aLongDownloadNameIsCut() {
    let content = SystemNotices.download(id: id, name: String(repeating: "a", count: 5000), isPrivate: false).content()
    #expect(content.body.count <= SystemNotices.longestName + 1)
  }

  @Test func tabsFromTheMacGroupByDeviceAndDropUnsafeLinks() throws {
    let notices = [
      ReceivedTabNotice(title: "Docs", url: "https://docs.example/a", device: "Studio", deviceID: "dev-1", spaceID: "work"),
      ReceivedTabNotice(title: "Run", url: "javascript:alert(1)", device: "Studio", deviceID: "dev-1", spaceID: "work"),
      ReceivedTabNotice(title: "", url: "https://news.example/", device: "Laptop", deviceID: "dev-2", spaceID: nil),
      ReceivedTabNotice(title: "More", url: "https://news.example/2", device: "Laptop", deviceID: "dev-2", spaceID: nil),
    ]
    let drafts = SystemNotices.macTabs(notices)
    try #require(drafts.count == 2)
    let studio = drafts[0].content()
    #expect(studio.title == "Studio")
    #expect(studio.body == "Docs")
    #expect(studio.threadIdentifier == "mac-tabs.dev-1")
    #expect(studio.userInfo[SystemNotices.urlKey] as? String == "https://docs.example/a")
    #expect(studio.filterCriteria == "work")
    #expect(studio.interruptionLevel == .passive)
    let laptop = drafts[1].content()
    #expect(laptop.body == "2 Tabs")
    #expect(laptop.userInfo.isEmpty)
    #expect(laptop.filterCriteria == nil)
  }

  @Test func aHostileDeviceIDFallsBackToOneThread() throws {
    let drafts = SystemNotices.macTabs([
      ReceivedTabNotice(title: "", url: "https://a.example/", device: "", deviceID: "../../evil id", spaceID: "bad space id")
    ])
    let content = try #require(drafts.first).content()
    #expect(content.threadIdentifier == "mac-tabs.mac")
    #expect(content.title == "Mac")
    #expect(content.body == "a.example")
    #expect(content.filterCriteria == nil)
  }
}

struct NotificationResponseTests {
  let id = UUID()
  let download = NotificationDraft.Category.download.rawValue
  let macTabs = NotificationDraft.Category.macTabs.rawValue

  @Test func theDefaultActionMatchesTheSystemIdentifier() {
    #expect(NotificationResponse.defaultAction == UNNotificationDefaultActionIdentifier)
  }

  @Test func downloadActionsNeedAValidID() {
    let info = [SystemNotices.downloadKey: id.uuidString]
    #expect(NotificationResponse.parse(action: NotificationResponse.defaultAction, category: download, info: info) == .openDownload(id))
    #expect(NotificationResponse.parse(action: SystemNotices.openAction, category: download, info: info) == .openDownload(id))
    #expect(NotificationResponse.parse(action: SystemNotices.filesAction, category: download, info: info) == .showDownloadInFiles(id))
    #expect(NotificationResponse.parse(action: "delete", category: download, info: info) == nil)
    let forged = [SystemNotices.downloadKey: "../../Library/Cookies"]
    #expect(NotificationResponse.parse(action: NotificationResponse.defaultAction, category: download, info: forged) == .showDownloads)
    #expect(NotificationResponse.parse(action: SystemNotices.filesAction, category: download, info: forged) == nil)
  }

  @Test(arguments: [
    "javascript:alert(1)", "file:///etc/passwd", "data:text/html,hi", "https://user:pw@bank.example/", "ardiarust://settings",
    "https://" + String(repeating: "a", count: 20_000) + ".example/",
  ])
  func aTabLinkIsValidatedLikeTypedInput(raw: String) {
    let parsed = NotificationResponse.parse(action: NotificationResponse.defaultAction, category: macTabs, info: [SystemNotices.urlKey: raw])
    if case .openTab(let url) = parsed {
      #expect(url.hasPrefix("https://") && !url.contains("@"))
    } else {
      #expect(parsed == nil)
    }
  }

  @Test func aTabLinkOpensAndUnknownPayloadsDoNothing() {
    let open = NotificationResponse.parse(
      action: SystemNotices.openAction, category: macTabs, info: [SystemNotices.urlKey: "https://docs.example/a"])
    #expect(open == .openTab(url: "https://docs.example/a"))
    #expect(NotificationResponse.parse(action: NotificationResponse.defaultAction, category: macTabs, info: [:]) == .showTabs)
    #expect(NotificationResponse.parse(action: NotificationResponse.defaultAction, category: "other", info: [:]) == nil)
    #expect(NotificationResponse.strings([SystemNotices.urlKey: 4, "extra": "x", SystemNotices.downloadKey: "y"]) == [SystemNotices.downloadKey: "y"])
  }
}

struct NotificationPreferencesTests {
  @Test func topicsAreOnUntilTurnedOff() throws {
    let suite = "test.notifications." + UUID().uuidString
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    let preferences = NotificationPreferences(defaults: defaults)
    #expect(preferences.isOn(.downloads))
    #expect(preferences.isOn(.macTabs))
    preferences.set(.macTabs, false)
    #expect(!NotificationPreferences(defaults: defaults).isOn(.macTabs))
    #expect(NotificationPreferences(defaults: defaults).isOn(.downloads))
  }
}
