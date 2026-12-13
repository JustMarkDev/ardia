import ArdiaSystem
import Foundation
import WidgetKit

nonisolated enum WidgetLinkKey {
  static let retryAfter: TimeInterval = 15 * 60

  static func current() -> LinkKey? {
    LinkKeyStore.shared?.loadOrCreate()
  }

  static func policy(for key: LinkKey?, now: Date = .now) -> TimelineReloadPolicy {
    key == nil ? .after(now.addingTimeInterval(retryAfter)) : .never
  }
}
