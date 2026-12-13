import CoreFoundation
import Foundation

public nonisolated enum OutboxSignal {
  public static func post() {
    CFNotificationCenterPostNotification(
      CFNotificationCenterGetDarwinNotifyCenter(),
      CFNotificationName(AppGroup.outboxNotification as CFString),
      nil,
      nil,
      true
    )
  }
}
