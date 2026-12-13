import Foundation

public nonisolated enum NotificationTopic: String, CaseIterable, Hashable, Sendable {
  case downloads
  case macTabs

  var key: String { "notifications." + rawValue }
}

public final class NotificationPreferences {
  private let defaults: UserDefaults

  public init(defaults: UserDefaults = .standard) {
    self.defaults = defaults
  }

  public func isOn(_ topic: NotificationTopic) -> Bool {
    defaults.object(forKey: topic.key) as? Bool ?? true
  }

  public func set(_ topic: NotificationTopic, _ on: Bool) {
    defaults.set(on, forKey: topic.key)
  }
}
