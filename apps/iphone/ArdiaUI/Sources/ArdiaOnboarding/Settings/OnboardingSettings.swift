import Observation

public protocol OnboardingSettings: AnyObject, Observable {
  var offersDefaultBrowser: Bool { get }
  var offersSync: Bool { get }
  var isSyncConnected: Bool { get }
  var startedFromSettings: Bool { get }
  var archiveInterval: ArchiveInterval { get }
  func value(for key: OnboardingSettingKey) -> Bool
  func set(_ key: OnboardingSettingKey, to value: Bool)
  func willOpenDefaultBrowserSettings()
}

extension OnboardingSettings {
  public var offer: OnboardingOffer {
    OnboardingOffer(defaultBrowser: offersDefaultBrowser, sync: offersSync)
  }
}
