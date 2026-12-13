import Foundation

nonisolated public enum NotificationAccess: Hashable, Sendable {
  case notAsked
  case allowed
  case denied
}

nonisolated public enum NotificationKind: String, CaseIterable, Hashable, Sendable, Identifiable {
  case downloads
  case macTabs

  public var id: String { rawValue }

  public var title: String {
    switch self {
    case .downloads: String(localized: "Downloads")
    case .macTabs: String(localized: "Tabs From Your Mac")
    }
  }
}

nonisolated public struct NotificationsState: Hashable, Sendable {
  public var access: NotificationAccess
  public var downloads: Bool
  public var macTabs: Bool

  public init(access: NotificationAccess = .notAsked, downloads: Bool = true, macTabs: Bool = true) {
    self.access = access
    self.downloads = downloads
    self.macTabs = macTabs
  }

  public func isOn(_ kind: NotificationKind) -> Bool {
    switch kind {
    case .downloads: downloads
    case .macTabs: macTabs
    }
  }

  public func kinds(_ offers: SettingsOffers) -> [NotificationKind] {
    NotificationKind.allCases.filter { $0 != .macTabs || offers.sync }
  }
}
