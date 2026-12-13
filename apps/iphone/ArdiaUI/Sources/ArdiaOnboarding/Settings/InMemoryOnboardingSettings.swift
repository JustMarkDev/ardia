import Foundation
import Observation

@Observable
public final class InMemoryOnboardingSettings: OnboardingSettings {
  public var offersDefaultBrowser: Bool
  public var offersSync: Bool
  public var isSyncConnected: Bool
  public var startedFromSettings: Bool
  public var archiveInterval: ArchiveInterval
  public private(set) var values: [OnboardingSettingKey: Bool]
  public private(set) var openedDefaultBrowserSettings = 0

  public init(
    offersDefaultBrowser: Bool = InMemoryOnboardingSettings.defaultBrowserEntitled(),
    offersSync: Bool = false,
    isSyncConnected: Bool = false,
    startedFromSettings: Bool = false,
    archiveInterval: ArchiveInterval = .standard,
    values: [OnboardingSettingKey: Bool] = [:]
  ) {
    self.offersDefaultBrowser = offersDefaultBrowser
    self.offersSync = offersSync
    self.isSyncConnected = isSyncConnected
    self.startedFromSettings = startedFromSettings
    self.archiveInterval = archiveInterval
    self.values = values
  }

  public func value(for key: OnboardingSettingKey) -> Bool {
    values[key] ?? key.defaultValue
  }

  public func set(_ key: OnboardingSettingKey, to value: Bool) {
    values[key] = value
  }

  public func willOpenDefaultBrowserSettings() {
    openedDefaultBrowserSettings += 1
  }

  public static func defaultBrowserEntitled(info: [String: Any]? = Bundle.main.infoDictionary) -> Bool {
    flag("ArdiaDefaultBrowser", in: info)
  }

  public static func demo(
    arguments: [String] = ProcessInfo.processInfo.arguments,
    info: [String: Any]? = Bundle.main.infoDictionary
  ) -> InMemoryOnboardingSettings {
    let settings = InMemoryOnboardingSettings(offersDefaultBrowser: defaultBrowserEntitled(info: info))
    guard flag("ArdiaTestBuild", in: info) else { return settings }
    switch argument("ArdiaOnboardingSync", in: arguments) {
    case "offer":
      settings.offersSync = true
    case "connected":
      settings.offersSync = true
      settings.isSyncConnected = true
    default:
      break
    }
    if let interval = argument("ArdiaArchiveInterval", in: arguments).flatMap(ArchiveInterval.init(rawValue:)) {
      settings.archiveInterval = interval
    }
    if argument("ArdiaOnboardingDefaultBrowser", in: arguments) == "NO" {
      settings.offersDefaultBrowser = false
    }
    return settings
  }

  private static func flag(_ key: String, in info: [String: Any]?) -> Bool {
    (info?[key] as? String)?.uppercased() == "YES"
  }

  private static func argument(_ name: String, in arguments: [String]) -> String? {
    guard let index = arguments.firstIndex(of: "-" + name) else { return nil }
    let next = arguments.index(after: index)
    guard next < arguments.endIndex else { return nil }
    return String(arguments[next].prefix(32))
  }
}
