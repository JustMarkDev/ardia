import ArdiaCoreKit
import ArdiaDesign
import ArdiaOnboarding
import Foundation
import Observation

@Observable
public final class LiveOnboardingSettings: OnboardingSettings {
  public let offersDefaultBrowser: Bool
  public let offersSync: Bool
  public var startedFromSettings = false
  public private(set) var revision = 0
  public private(set) var openedDefaultBrowserSettings = 0

  @ObservationIgnored private let runtime: CoreRuntime
  @ObservationIgnored private let sync: SyncCoordinator

  public init(runtime: CoreRuntime, sync: SyncCoordinator, offersDefaultBrowser: Bool, offersSync: Bool = true) {
    self.runtime = runtime
    self.sync = sync
    self.offersDefaultBrowser = offersDefaultBrowser
    self.offersSync = offersSync
  }

  public var isSyncConnected: Bool { sync.isEnabled }

  public var archiveInterval: ArdiaOnboarding.ArchiveInterval {
    _ = revision
    guard case .text(let raw) = runtime.client?.settings.get(key: .autoArchiveInterval) else { return .standard }
    return ArdiaOnboarding.ArchiveInterval(rawValue: raw) ?? .standard
  }

  public var selectedPreset: SpacePreset {
    _ = revision
    guard case .text(let raw) = getByName("settings.color") else { return .plum }
    return SpacePreset(rawValue: raw) ?? .plum
  }

  public var prefersGlass: Bool {
    _ = revision
    guard case .text(let raw) = getByName("settings.interfaceStyle") else { return true }
    return raw != "classic"
  }

  public var appearanceScheme: String {
    _ = revision
    guard case .text(let raw) = getByName("settings.schemeChoice") else { return "system" }
    return raw
  }

  public var searchEngineID: String {
    _ = revision
    guard case .text(let raw) = getByName("browsing.searchEngine") else { return "google" }
    return raw
  }

  public var deckGrid: Bool {
    _ = revision
    guard case .bool(let grid) = getByName("tabs.deckGrid") else { return false }
    return grid
  }

  public func setPreset(_ preset: SpacePreset) {
    setByName("settings.color", to: .text(preset.rawValue))
  }

  public func setPrefersGlass(_ glass: Bool) {
    setByName("settings.interfaceStyle", to: .text(glass ? "glass" : "classic"))
  }

  public func setAppearanceScheme(_ scheme: String) {
    setByName("settings.schemeChoice", to: .text(scheme))
  }

  public func setSearchEngine(_ id: String) {
    setByName("browsing.searchEngine", to: .text(id))
    if let client = runtime.client {
      runtime.configureOmnibox(client, customEngines: runtime.syncView?.search?.customEngines ?? [])
    }
  }

  public func setDeckGrid(_ grid: Bool) {
    setByName("tabs.deckGrid", to: .bool(grid))
  }

  public func setArchiveInterval(_ interval: ArdiaOnboarding.ArchiveInterval) {
    guard let client = runtime.client else { return }
    try? client.settings.set(key: .autoArchiveInterval, value: .text(interval.rawValue))
    revision &+= 1
  }

  private func getByName(_ name: String) -> SettingValue? {
    guard let settings = runtime.client?.settings,
      let key = settings.all().first(where: { $0.name == name })?.key
    else { return nil }
    return settings.get(key: key)
  }

  private func setByName(_ name: String, to value: SettingValue) {
    guard let settings = runtime.client?.settings,
      let key = settings.all().first(where: { $0.name == name })?.key
    else { return }
    try? settings.set(key: key, value: value)
    revision &+= 1
  }

  nonisolated static func coreKey(_ key: OnboardingSettingKey) -> SettingKey {
    switch key {
    case .blockingAds: .blockingAds
    case .blockingTrackers: .blockingTrackers
    case .blockingCookieBanners: .blockingCookieBanners
    case .telemetrySharing: .telemetrySharing
    case .finishedOnboarding: .finishedOnboarding
    }
  }

  public func value(for key: OnboardingSettingKey) -> Bool {
    _ = revision
    switch runtime.client?.settings.get(key: Self.coreKey(key)) {
    case .bool(let on): return on
    case .text(let raw) where key == .telemetrySharing: return raw == "on"
    default: return key.defaultValue
    }
  }

  public func set(_ key: OnboardingSettingKey, to value: Bool) {
    guard let client = runtime.client else { return }
    let stored: SettingValue = key == .telemetrySharing ? .text(value ? "on" : "off") : .bool(value)
    try? client.settings.set(key: Self.coreKey(key), value: stored)
    if key == .finishedOnboarding, value { startedFromSettings = false }
    revision &+= 1
  }

  public func willOpenDefaultBrowserSettings() {
    openedDefaultBrowserSettings += 1
  }

  public var needsOnboarding: Bool {
    guard let client = runtime.client else { return false }
    return client.settings.get(key: .finishedOnboarding) != .bool(true)
  }
}
