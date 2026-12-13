import ArdiaRuntime
import ArdiaShell
import ArdiaSystem
import ArdiaWeb
import Foundation
import UIKit

enum NotificationsDemo {
  static var notifications: LiveNotifications?

  static func start(model: AppModel, arguments: [String]) {
    guard BuildFlags.isTestBuild, let index = arguments.firstIndex(of: "-ArdiaNotify"), arguments.indices.contains(index + 1) else { return }
    let isPrivate = arguments[index + 1] == "private"
    let notifications = LiveNotifications(model: model, downloads: WebSession.shared.downloads)
    self.notifications = notifications
    let id = UUID()
    Task {
      try? await Task.sleep(for: .seconds(3))
      notifications.showFinishedDownload(id: id, name: "Field Guide.pdf", isPrivate: false)
      for await _ in NotificationCenter.default.notifications(named: UIApplication.didEnterBackgroundNotification) {
        try? await Task.sleep(for: .seconds(2))
        notifications.showFinishedDownload(id: id, name: isPrivate ? "Private Notes.pdf" : "Field Guide.pdf", isPrivate: isPrivate)
        try? await Task.sleep(for: .seconds(1))
        notifications.receivedTabs([
          ReceivedTabNotice(title: "Liquid Glass Overview", url: "https://developer.apple.com/design/", device: "MacBook Pro", deviceID: "demo-mac", spaceID: nil)
        ])
      }
    }
  }
}
