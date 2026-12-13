nonisolated public enum DefaultBrowserCopy {
  public static let title = "Make Ardia your default browser"
  public static let subtitle = "Open links from other apps in Ardia."
  public static let steps = ["Open Ardia in Settings", "Tap Default Browser App", "Select Ardia"]
  public static let action = "Open Ardia in Settings"
  public static let later = "Maybe Later"

  public static func numbered(_ steps: [String] = steps) -> [String] {
    steps.enumerated().map { index, step in "\(index + 1). \(step)" }
  }
}
