import ArdiaDesign
import Observation

public protocol OnboardingSettings: AnyObject, Observable {
  var offersDefaultBrowser: Bool { get }
  var offersSync: Bool { get }
  var isSyncConnected: Bool { get }
  var startedFromSettings: Bool { get }
  var archiveInterval: ArchiveInterval { get }
  var selectedPreset: SpacePreset { get }
  var prefersGlass: Bool { get }
  var appearanceScheme: String { get }
  var searchEngineID: String { get }
  var deckGrid: Bool { get }
  func value(for key: OnboardingSettingKey) -> Bool
  func set(_ key: OnboardingSettingKey, to value: Bool)
  func setPreset(_ preset: SpacePreset)
  func setPrefersGlass(_ glass: Bool)
  func setAppearanceScheme(_ scheme: String)
  func setSearchEngine(_ id: String)
  func setDeckGrid(_ grid: Bool)
  func setArchiveInterval(_ interval: ArchiveInterval)
  func willOpenDefaultBrowserSettings()
}

extension OnboardingSettings {
  public var offer: OnboardingOffer {
    OnboardingOffer(defaultBrowser: offersDefaultBrowser, sync: offersSync)
  }

  public var selectedPreset: SpacePreset { .plum }
  public var prefersGlass: Bool { true }
  public var appearanceScheme: String { "system" }
  public var searchEngineID: String { "google" }
  public var deckGrid: Bool { false }
  public func setPreset(_ preset: SpacePreset) {}
  public func setPrefersGlass(_ glass: Bool) {}
  public func setAppearanceScheme(_ scheme: String) {}
  public func setSearchEngine(_ id: String) {}
  public func setDeckGrid(_ grid: Bool) {}
  public func setArchiveInterval(_ interval: ArchiveInterval) {}
}
