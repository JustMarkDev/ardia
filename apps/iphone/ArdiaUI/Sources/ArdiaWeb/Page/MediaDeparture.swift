import Foundation

nonisolated public struct MediaDeparture: Sendable {
  public static let floatGrace: Duration = .milliseconds(1500)

  public struct Leaving: Equatable, Sendable {
    public var now: MediaCommand
    public var checkAfterGrace: Int?
  }

  private var departure = 0
  private var away = false

  public init() {}

  public mutating func left(keepsPlaying: Bool, pictureInPictureSupported: Bool) -> Leaving? {
    departure += 1
    away = true
    guard !keepsPlaying else { return nil }
    guard pictureInPictureSupported else { return Leaving(now: .pauseUnlessFloating, checkAfterGrace: nil) }
    return Leaving(now: .pauseUnlessFloatingOrFullScreen, checkAfterGrace: departure)
  }

  public mutating func returned() {
    departure += 1
    away = false
  }

  public func afterGrace(_ departed: Int, keepsPlaying: Bool) -> MediaCommand? {
    guard departed == departure, away, !keepsPlaying else { return nil }
    return .pauseUnlessFloating
  }
}
