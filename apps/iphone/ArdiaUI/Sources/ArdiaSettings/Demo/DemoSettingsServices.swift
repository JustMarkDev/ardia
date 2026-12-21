import ArdiaShell
import Foundation
import Observation

@Observable
public final class DemoSettingsServices: SettingsServices {
  public var offers = SettingsOffers()
  public var sync = SyncSummary.off
  public var connect = ConnectProgress()
  public var scanner = ScannerState.scanning
  public var passwords = PasswordsState()
  public var notifications = NotificationsState()
  public var filterLists = DemoSettingsServices.lists
  public var myFilters = ""
  public var trustedHosts: [String] = ["news.ycombinator.com", "nytimes.com"]
  public var siteEntries: [String: SiteEntry] = [:]
  public var sitePermissions = [SitePermissionRow(host: "meet.google.com", kinds: ["camera", "microphone"]), SitePermissionRow(host: "maps.apple.com", kinds: ["location"])]
  public var engines = DemoSettingsServices.builtInEngines
  public var syncedEngine: String?
  public var appIcon = AppIcon.standard
  public var appVersion = "1.0 (100)"
  public var isBusy: Set<SettingsBusy> = []
  public var listRefusal: String?
  public var themes: (any ThemeMaker)?
  public var macTheme: (Bool) -> SavedTheme? = { _ in nil }
  public private(set) var commands: [SettingsCommand] = []
  private let storage: InMemorySettingsStorage

  public init(storage: InMemorySettingsStorage = InMemorySettingsStorage()) {
    self.storage = storage
  }

  public func value(_ key: SettingsKey) -> SettingsValue {
    storage.value(key)
  }

  public func set(_ key: SettingsKey, to value: SettingsValue) {
    storage.set(key, to: value)
  }

  public func updateSite(_ host: String, _ change: (inout SiteEntry) -> Void) {
    let key = SiteStore.normalize(host)
    guard !key.isEmpty else { return }
    var entry = siteEntries[key] ?? SiteEntry()
    change(&entry)
    siteEntries[key] = entry.isEmpty ? nil : entry
  }

  public func setTrustedHosts(_ hosts: [String]) -> Bool {
    trustedHosts = hosts
    return true
  }

  public func checkPhrase(_ text: String) -> PhraseStatus {
    let words = text.split(whereSeparator: \.isWhitespace)
    return PhraseStatus(wordCount: words.count, isValid: words.count == 24 && words.allSatisfy { $0.allSatisfy(\.isLetter) })
  }

  public func run(_ command: SettingsCommand) async -> Bool {
    commands.append(command)
    switch command {
    case .setAppIcon(let icon):
      appIcon = icon
    case .setList(let id, let on):
      if let index = filterLists.firstIndex(where: { $0.id == id }) { filterLists[index].isOn = on }
    case .untrust(let host):
      trustedHosts.removeAll { $0 == host }
    case .revoke(let host, let kind):
      let key = SiteStore.normalize(host)
      if let kind, let index = sitePermissions.firstIndex(where: { SiteStore.normalize($0.host) == key }) {
        sitePermissions[index].kinds.removeAll { $0 == kind }
        if sitePermissions[index].kinds.isEmpty { sitePermissions.remove(at: index) }
      } else {
        sitePermissions.removeAll { SiteStore.normalize($0.host) == key }
      }
    case .addList(let address):
      switch CustomFilterList.address(address) {
      case .failure(let refusal):
        listRefusal = refusal.message
        return false
      case .success(let url):
        let id = CustomFilterList.id(for: url)
        guard !filterLists.contains(where: { $0.id == id }) else {
          listRefusal = FilterListRefusal.alreadyAdded.message
          return false
        }
        listRefusal = nil
        filterLists.append(FilterListRow(id: id, title: url.host() ?? address, group: String(localized: "Your Lists"), isOn: true, isCustom: true, rules: 1240, source: url.absoluteString))
      }
    case .removeList(let id):
      filterLists.removeAll { $0.id == id && $0.isCustom }
    case .setMyFilters(let text): myFilters = text
    case .setPasswordsEnabled(let on): passwords.enabled = on
    case .setOfferToSave(let on): passwords.offerToSave = on
    case .clearNeverSaved: passwords.neverSaved = 0
    case .setDeviceName(let name): sync.deviceName = name
    case .stopSyncing: sync = .off
    case .usePhrase, .scannedCode: connect.phraseAdded = true
    case .setNotifications(let kind, let on):
      switch kind {
      case .downloads: notifications.downloads = on
      case .macTabs: notifications.macTabs = on
      }
    default: break
    }
    return true
  }

  public static let builtInEngines = [
    ("google", "Google"), ("bing", "Bing"), ("duckduckgo", "DuckDuckGo"), ("perplexity", "Perplexity"), ("chatgpt", "ChatGPT"),
    ("claude", "Claude"), ("ecosia", "Ecosia"), ("brave", "Brave"), ("kagi", "Kagi"), ("startpage", "Startpage"),
    ("yahoo", "Yahoo"), ("baidu", "Baidu"), ("yandex", "Yandex"),
  ].map { SearchEngineRow(id: $0.0, name: $0.1) }

  public static let lists: [FilterListRow] = [
    FilterListRow(id: "ublock-filters", title: "uBlock filters", group: "Built-in uBlock Filters", isOn: true, isDefault: true, rules: 38_412, skipped: 211, lastUpdated: "Today", source: "https://ublockorigin.github.io/uAssets/filters/filters.min.txt"),
    FilterListRow(id: "ublock-privacy", title: "uBlock filters – Privacy", group: "Built-in uBlock Filters", isOn: true, isDefault: true, rules: 4_102, lastUpdated: "Today", source: "https://ublockorigin.github.io/uAssets/filters/privacy.min.txt"),
    FilterListRow(id: "easylist", title: "EasyList", group: "Ads", isOn: true, isDefault: true, rules: 61_340, skipped: 95, lastUpdated: "Yesterday", source: "https://easylist.to/easylist/easylist.txt"),
    FilterListRow(id: "easyprivacy", title: "EasyPrivacy", group: "Privacy", isOn: true, isDefault: true, rules: 47_210, lastUpdated: "Yesterday", source: "https://easylist.to/easylist/easyprivacy.txt"),
    FilterListRow(id: "urlhaus", title: "Online Malicious URL Blocklist", group: "Malware Protection", isOn: true, isDefault: true, rules: 9_833, lastUpdated: "Today", source: "https://malware-filter.gitlab.io/urlhaus-filter/urlhaus-filter-online.txt"),
    FilterListRow(id: "adguard-annoyances", title: "AdGuard Annoyances", group: "Cookie Notices and Annoyances", isOn: false, rules: 52_007, source: "https://filters.adtidy.org/extension/ublock/filters/14.txt"),
  ]

  public static func forLaunch() -> DemoSettingsServices {
    named(SettingsDemo.argument("ArdiaSettingsDemo") ?? "default")
  }

  public static func named(_ name: String) -> DemoSettingsServices {
    let services = DemoSettingsServices()
    let mac = SyncDeviceRow(id: "mac", name: "MacBook Pro", kind: .laptop, lastSeen: String(localized: "Just Now"))
    let studio = SyncDeviceRow(id: "studio", name: "Mac Studio", kind: .desktop, lastSeen: String(localized: "3 hr. ago"))
    switch name {
    case "connected", "passwords", "passwordsLost", "passwordsLocked":
      services.sync = SyncSummary(isEnabled: true, statusText: String(localized: "Synced Just Now"), deviceName: "Luke’s iPhone", folderName: "Ardia Sync", devices: [mac, studio])
      services.passwords = PasswordsState(
        enabled: name != "connected", count: 214, neverSaved: 3, lockUnavailable: name == "passwordsLocked", needsPairing: name == "passwordsLost")
      services.syncedEngine = nil
    case "folder":
      services.sync = SyncSummary(isEnabled: true, attention: .folder, deviceName: "iPhone", folderName: "Ardia Sync")
    case "phrase":
      services.connect = ConnectProgress(phraseAdded: true)
    case "reset":
      services.sync = SyncSummary(isEnabled: true, attention: .reset)
    case "denied": services.scanner = .denied
    case "rejected": services.scanner = .rejected
    case "unavailable": services.scanner = .unavailable
    case "notificationsOff":
      services.notifications = NotificationsState(access: .denied)
    case "nosync":
      services.offers = SettingsOffers(sync: false, passwords: false)
    default: break
    }
    return services
  }
}
