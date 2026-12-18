import ArdiaShell
import Foundation

nonisolated public enum SearchOutcome: Hashable, Sendable {
  case open(ValidatedUrl, incognito: Bool)
  case switchTab(id: String)
  case copy(String)
  case browseForMe(String)
  case settings(page: String?)
  case fillField(String)
  case refused
  case nothing
}

nonisolated public enum SearchTiming {
  public static let localDebounce: Duration = .milliseconds(40)
  public static let remoteDebounce: Duration = .milliseconds(120)
  public static let remoteTimeout: Duration = .seconds(4)
  public static let longestRemoteBody = 256 * 1024
  public static let typedLimit = 9
  public static let idleLimit = 5
}

nonisolated public enum SearchDismiss {
  public static let activation: CGFloat = 10
  public static let horizontalFailure: CGFloat = 24
  public static let upwardLimit: CGFloat = 36
  public static let keyboardRelease: CGFloat = 8
  public static let flingVelocity: CGFloat = 800
  public static let keepVelocity: CGFloat = -250
  public static let projection: CGFloat = 0.12
  public static let foldDistance: CGFloat = 320

  public static func shouldDismiss(translation: CGFloat, velocity: CGFloat, height: CGFloat) -> Bool {
    if velocity >= flingVelocity { return true }
    if velocity <= keepVelocity { return false }
    return translation + projection * velocity >= min(height * 0.35, 120)
  }

  public static func offset(for translation: CGFloat) -> CGFloat {
    guard translation < 0 else { return translation }
    let pull = -translation
    return -upwardLimit * (1 - 1 / (pull / upwardLimit + 1))
  }
}
