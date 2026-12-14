import Foundation

nonisolated public struct MiniPlayerDock: Hashable, Sendable {
  public static let resting = MiniPlayerDock(fold: 0, hidden: false, dark: nil)

  public let fold: Double
  public let hidden: Bool
  public let dark: Bool?

  public init(fold: Double, hidden: Bool, dark: Bool?) {
    self.fold = fold
    self.hidden = hidden
    self.dark = dark
  }

  public static func on(_ surface: Surface, browsing: MiniPlayerDock) -> MiniPlayerDock {
    surface == .browsing ? browsing : .resting
  }
}
