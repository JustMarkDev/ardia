import ArdiaCoreKit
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
