import Foundation

nonisolated public enum SyncAttention: Hashable, Sendable {
  case none
  case folder
  case phrase
  case reset
  case stalled
}

nonisolated public struct SyncDeviceRow: Hashable, Sendable, Identifiable {
  public enum Kind: String, Hashable, Sendable {
    case laptop
    case desktop
    case phone
  }

  public var id: String
  public var name: String
  public var kind: Kind
  public var lastSeen: String?

  public init(id: String, name: String, kind: Kind, lastSeen: String? = nil) {
    self.id = id
    self.name = name
    self.kind = kind
    self.lastSeen = lastSeen
  }

  public var systemImage: String {
    switch kind {
    case .laptop: "laptopcomputer"
    case .desktop: "desktopcomputer"
    case .phone: "iphone"
    }
  }
}

nonisolated public struct SyncSummary: Hashable, Sendable {
  public var isEnabled: Bool
  public var attention: SyncAttention
  public var statusText: String
  public var hasOversized: Bool
  public var deviceName: String
  public var folderName: String?
  public var devices: [SyncDeviceRow]
  public var passwordsLeftOnPhone: Bool

  public init(isEnabled: Bool = false, attention: SyncAttention = .none, statusText: String = "", hasOversized: Bool = false, deviceName: String = "iPhone", folderName: String? = nil, devices: [SyncDeviceRow] = [], passwordsLeftOnPhone: Bool = false) {
    self.isEnabled = isEnabled
    self.attention = attention
    self.statusText = statusText
    self.hasOversized = hasOversized
    self.deviceName = deviceName
    self.folderName = folderName
    self.devices = devices
    self.passwordsLeftOnPhone = passwordsLeftOnPhone
  }

  public static let off = SyncSummary()
}

nonisolated public struct ConnectProgress: Hashable, Sendable {
  public var phraseAdded: Bool
  public var isConnecting: Bool
  public var folderProblem: String?

  public init(phraseAdded: Bool = false, isConnecting: Bool = false, folderProblem: String? = nil) {
    self.phraseAdded = phraseAdded
    self.isConnecting = isConnecting
    self.folderProblem = folderProblem
  }
}

nonisolated public enum ScannerState: String, Hashable, Sendable, CaseIterable {
  case scanning
  case rejected
  case denied
  case unavailable
}

nonisolated public struct PhraseStatus: Hashable, Sendable {
  public var wordCount: Int
  public var expectedWords: Int
  public var unknownWordIndexes: [Int]
  public var isValid: Bool

  public init(wordCount: Int, expectedWords: Int = 24, unknownWordIndexes: [Int] = [], isValid: Bool = false) {
    self.wordCount = wordCount
    self.expectedWords = expectedWords
    self.unknownWordIndexes = unknownWordIndexes
    self.isValid = isValid
  }
}

nonisolated public struct PasswordsState: Hashable, Sendable {
  public var supported: Bool
  public var enabled: Bool
  public var count: Int
  public var offerToSave: Bool
  public var neverSaved: Int
  public var needsPasscode: Bool
  public var lockUnavailable: Bool
  public var saveFailed: Bool
  public var leftOnPhone: Bool
  public var needsPairing: Bool

  public init(supported: Bool = true, enabled: Bool = false, count: Int = 0, offerToSave: Bool = true, neverSaved: Int = 0, needsPasscode: Bool = false, lockUnavailable: Bool = false, saveFailed: Bool = false, leftOnPhone: Bool = false, needsPairing: Bool = false) {
    self.supported = supported
    self.enabled = enabled
    self.count = count
    self.offerToSave = offerToSave
    self.neverSaved = neverSaved
    self.needsPasscode = needsPasscode
    self.lockUnavailable = lockUnavailable
    self.saveFailed = saveFailed
    self.leftOnPhone = leftOnPhone
    self.needsPairing = needsPairing
  }
}

nonisolated public enum FilterListStatus: Hashable, Sendable {
  case ready
  case updating
  case failed(String)
}

nonisolated public struct FilterListRow: Hashable, Sendable, Identifiable {
  public var id: String
  public var title: String
  public var group: String
  public var isOn: Bool
  public var isDefault: Bool
  public var isCustom: Bool
  public var rules: Int
  public var skipped: Int
  public var lastUpdated: String?
  public var source: String
  public var status: FilterListStatus

  public init(id: String, title: String, group: String, isOn: Bool, isDefault: Bool = false, isCustom: Bool = false, rules: Int = 0, skipped: Int = 0, lastUpdated: String? = nil, source: String = "", status: FilterListStatus = .ready) {
    self.id = id
    self.title = title
    self.group = group
    self.isOn = isOn
    self.isDefault = isDefault
    self.isCustom = isCustom
    self.rules = rules
    self.skipped = skipped
    self.lastUpdated = lastUpdated
    self.source = source
    self.status = status
  }
}

nonisolated public struct SearchEngineRow: Hashable, Sendable, Identifiable {
  public var id: String
  public var name: String

  public init(id: String, name: String) {
    self.id = id
    self.name = name
  }
}

nonisolated public struct SitePermissionRow: Hashable, Sendable, Identifiable {
  public var host: String
  public var kinds: [String]

  public var id: String { host }

  public init(host: String, kinds: [String]) {
    self.host = host
    self.kinds = kinds
  }
}

nonisolated public struct SettingsOffers: Hashable, Sendable {
  public var sync: Bool
  public var passwords: Bool
  public var pictureInPicture: Bool
  public var experimental: Bool
  public var pinchToSummarize: Bool
  public var defaultBrowser: Bool
  public var isDefaultBrowser: Bool
  public var appIcons: Bool
  public var spacesSplit: Bool

  public init(sync: Bool = true, passwords: Bool = true, pictureInPicture: Bool = true, experimental: Bool = false, pinchToSummarize: Bool = false, defaultBrowser: Bool = true, isDefaultBrowser: Bool = false, appIcons: Bool = true, spacesSplit: Bool = false) {
    self.sync = sync
    self.passwords = passwords
    self.pictureInPicture = pictureInPicture
    self.experimental = experimental
    self.pinchToSummarize = pinchToSummarize
    self.defaultBrowser = defaultBrowser
    self.isDefaultBrowser = isDefaultBrowser
    self.appIcons = appIcons
    self.spacesSplit = spacesSplit
  }
}

nonisolated public enum SettingsCommand: Hashable, Sendable {
  case syncNow
  case stopSyncing
  case removePasswordsFromPhone
  case chooseFolder
  case setDeviceName(String)
  case usePhrase(String)
  case scannedCode(String)
  case clearData(ClearChoice, ClearRange)
  case updateLists
  case setList(id: String, on: Bool)
  case addList(url: String)
  case removeList(id: String)
  case restoreDefaultLists
  case setMyFilters(String)
  case untrust(host: String)
  case revoke(host: String, kind: String?)
  case setPasswordsEnabled(Bool)
  case setOfferToSave(Bool)
  case clearNeverSaved
  case exportTabs
  case openDefaultBrowserSettings
  case setAppIcon(AppIcon)
  case openInNewTab(String)
  case setUpAgain
  case setNotifications(NotificationKind, Bool)
  case openNotificationSettings
}
