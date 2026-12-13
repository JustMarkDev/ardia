import Foundation
import UIKit
import WidgetKit

enum WidgetRefresh {
  private static var observer: (any NSObjectProtocol)?

  static func install(center: NotificationCenter = .default) {
    WidgetCenter.shared.reloadAllTimelines()
    guard observer == nil else { return }
    observer = center.addObserver(forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main) { _ in
      WidgetCenter.shared.reloadAllTimelines()
    }
  }
}
