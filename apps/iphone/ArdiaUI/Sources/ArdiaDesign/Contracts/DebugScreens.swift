import SwiftUI

nonisolated public struct DebugScreenLink: Sendable {
  let make: @MainActor @Sendable () -> AnyView

  public init(_ make: @escaping @MainActor @Sendable () -> AnyView) {
    self.make = make
  }

  @MainActor public func view() -> AnyView { make() }
}

nonisolated extension EnvironmentValues {
  @Entry public var designSystemGallery: DebugScreenLink? = nil
}
