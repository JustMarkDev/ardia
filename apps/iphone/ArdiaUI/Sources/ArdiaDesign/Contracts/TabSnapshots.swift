import SwiftUI

@MainActor
public protocol TabSnapshotProviding: AnyObject, Observable {
  var revision: Int { get }
  func snapshot(for tabID: String) -> Image?
}

nonisolated extension EnvironmentValues {
  @Entry public var tabSnapshots: (any TabSnapshotProviding)?
}
