import Observation
import SwiftUI

@MainActor
public protocol TabCleanup: AnyObject, Observable {
  var duplicateTabCount: Int { get }
  func closeDuplicateTabs()
}

nonisolated public enum TabCleanupCopy {
  public static func closeDuplicates(_ count: Int) -> String {
    String(localized: "Close Duplicate Tabs (\(count))")
  }

  public static func closedDuplicates(_ count: Int) -> String {
    count == 1 ? String(localized: "Closed 1 Duplicate Tab") : String(localized: "Closed \(count) Duplicate Tabs")
  }
}

nonisolated extension EnvironmentValues {
  @Entry public var tabCleanup: (any TabCleanup)?
}
