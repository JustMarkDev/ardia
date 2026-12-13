import Foundation

nonisolated public enum ReaderTheme: String, CaseIterable, Hashable, Sendable {
  case light
  case sepia
  case dark
}

nonisolated public struct ReaderPreferences: Hashable, Sendable {
  public static let steps: [Double] = [0.8, 0.9, 1, 1.12, 1.25, 1.4, 1.6]
  public static let defaultStep = 2
  public static let body = 19.0

  public var step: Int
  public var serif: Bool
  public var theme: ReaderTheme?

  public init(step: Int = ReaderPreferences.defaultStep, serif: Bool = true, theme: ReaderTheme? = nil) {
    self.step = min(max(step, 0), Self.steps.count - 1)
    self.serif = serif
    self.theme = theme
  }

  public var bodySize: Double { Self.body * Self.steps[step] }
  public var canShrink: Bool { step > 0 }
  public var canGrow: Bool { step < Self.steps.count - 1 }

  public func shrunk() -> ReaderPreferences { ReaderPreferences(step: step - 1, serif: serif, theme: theme) }
  public func grown() -> ReaderPreferences { ReaderPreferences(step: step + 1, serif: serif, theme: theme) }
}
