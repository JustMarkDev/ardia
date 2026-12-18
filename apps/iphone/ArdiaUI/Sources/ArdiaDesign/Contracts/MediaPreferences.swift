import SwiftUI

nonisolated public struct MediaPreferences: Hashable, Sendable {
  public static let skipChoices: [Double] = [10, 15, 30]
  public static let standardSkip: Double = 15

  public var keepsPlaying: Bool
  public var autoPictureInPicture: Bool
  public var miniPlayer: Bool
  public var skipSeconds: Double

  public init(keepsPlaying: Bool = true, autoPictureInPicture: Bool = true, miniPlayer: Bool = true, skipSeconds: Double = standardSkip) {
    self.keepsPlaying = keepsPlaying
    self.autoPictureInPicture = autoPictureInPicture
    self.miniPlayer = miniPlayer
    self.skipSeconds = Self.skipChoices.contains(skipSeconds) ? skipSeconds : Self.standardSkip
  }

  public var skipBackSymbol: String { "gobackward.\(Int(skipSeconds))" }
  public var skipForwardSymbol: String { "goforward.\(Int(skipSeconds))" }
}

nonisolated extension EnvironmentValues {
  @Entry public var mediaPreferences = MediaPreferences()
}
