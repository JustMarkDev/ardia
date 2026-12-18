import ArdiaShell
import Foundation
import Observation
import SwiftUI

public protocol SettingsServices: SettingsStorage {
  var offers: SettingsOffers { get }
  var sync: SyncSummary { get }
  var connect: ConnectProgress { get }
  var scanner: ScannerState { get }
  var passwords: PasswordsState { get }
  var notifications: NotificationsState { get }
  var filterLists: [FilterListRow] { get }
  var myFilters: String { get }
  var trustedHosts: [String] { get }
  var sitePermissions: [SitePermissionRow] { get }
  var siteEntries: [String: SiteEntry] { get }
  func updateSite(_ host: String, _ change: (inout SiteEntry) -> Void)
  func setTrustedHosts(_ hosts: [String]) -> Bool
  var engines: [SearchEngineRow] { get }
  var syncedEngine: String? { get }
  var appIcon: AppIcon { get }
  var appVersion: String { get }
  var themes: (any ThemeMaker)? { get }
  var macTheme: (Bool) -> SavedTheme? { get }
  var isBusy: Set<SettingsBusy> { get }
  var listRefusal: String? { get }
  func checkPhrase(_ text: String) -> PhraseStatus
  func run(_ command: SettingsCommand) async -> Bool
}

nonisolated public enum SettingsBusy: Hashable, Sendable {
  case syncing
  case stopping
  case updatingLists
  case clearing
  case connecting
}

nonisolated extension EnvironmentValues {
  @Entry public var settingsServices: (any SettingsServices)?
}
