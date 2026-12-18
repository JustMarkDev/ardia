import Foundation

nonisolated public struct MediaReport: Hashable, Sendable {
  public enum State: String, Hashable, Sendable {
    case playing
    case paused
    case ended
  }

  public static let longestText = 300
  public static let longestDuration = 60.0 * 60 * 24 * 7

  public var state: State
  public var title: String
  public var artist: String
  public var duration: Double?
  public var position: Double
  public var rate: Double
  public var isVideo: Bool
  public var inPictureInPicture: Bool
  var automaticRequestID: String?
  var supportsPictureInPicture = false

  var canPopOut: Bool {
    isVideo && state == .playing && !inPictureInPicture && supportsPictureInPicture
  }

  public init(state: State, title: String, artist: String, duration: Double?, position: Double, rate: Double, isVideo: Bool, inPictureInPicture: Bool = false) {
    self.state = state
    self.title = title
    self.artist = artist
    self.duration = duration
    self.position = position
    self.rate = rate
    self.isVideo = isVideo
    self.inPictureInPicture = inPictureInPicture
  }

  public static func shown(_ report: MediaReport, replacing current: MediaReport?) -> MediaReport? {
    switch report.state {
    case .ended: nil
    case .paused: current == nil && !report.inPictureInPicture ? nil : report
    case .playing: report
    }
  }

  public static func parse(_ body: Any) -> MediaReport? {
    guard let fields = body as? [String: Any], fields.count <= 16 else { return nil }
    guard let stateText = fields["state"] as? String, let state = State(rawValue: stateText) else { return nil }
    let duration = number(fields["duration"]).flatMap { $0 > 0 && $0 <= longestDuration ? $0 : nil }
    let rawPosition = number(fields["position"]) ?? 0
    let position = min(max(rawPosition, 0), duration ?? longestDuration)
    let rate = number(fields["rate"]).map { min(max($0, 0), 16) } ?? (state == .playing ? 1 : 0)
    var report = MediaReport(
      state: state,
      title: text(fields["title"]),
      artist: text(fields["artist"]),
      duration: duration,
      position: position,
      rate: rate,
      isVideo: (fields["video"] as? Bool) ?? false,
      inPictureInPicture: (fields["pip"] as? Bool) ?? false
    )
    report.supportsPictureInPicture = fields["canPip"] as? Bool == true
    report.automaticRequestID = (fields["autoPip"] as? String).flatMap { UUID(uuidString: $0)?.uuidString }
    return report
  }

  static func number(_ value: Any?) -> Double? {
    guard let value = value as? NSNumber, CFGetTypeID(value) != CFBooleanGetTypeID() else { return nil }
    let double = value.doubleValue
    return double.isFinite ? double : nil
  }

  static func text(_ value: Any?) -> String {
    guard let value = value as? String else { return "" }
    var scalars = String.UnicodeScalarView()
    var kept = 0
    for scalar in value.unicodeScalars {
      guard kept < longestText else { break }
      switch scalar.properties.generalCategory {
      case .control, .format, .privateUse, .unassigned, .surrogate, .lineSeparator, .paragraphSeparator: continue
      default:
        scalars.append(scalar)
        kept += 1
      }
    }
    return String(scalars).trimmingCharacters(in: .whitespaces)
  }
}

nonisolated public enum MediaCommand: String, Hashable, Sendable {
  case play
  case pause
  case skipBack
  case skipForward
  case pictureInPicture
  case enterPictureInPicture
  case pauseUnlessFloating
  case pauseUnlessFloatingOrFullScreen

  var needsVideo: Bool { self == .pictureInPicture || self == .enterPictureInPicture }
}

nonisolated public enum MediaChange: Hashable, Sendable {
  case none
  case seek
  case presentation
}

extension MediaReport {
  public static let seekTolerance = 1.5

  public static func change(from anchor: MediaReport?, to next: MediaReport?, elapsed: Double) -> MediaChange {
    guard let anchor, let next else { return anchor == nil && next == nil ? .none : .presentation }
    var comparable = next
    comparable.position = anchor.position
    guard comparable == anchor else { return .presentation }
    let travelled = anchor.state == .playing ? anchor.rate * max(elapsed, 0) : 0
    let expected = min(anchor.position + travelled, anchor.duration ?? .infinity)
    return abs(next.position - expected) > seekTolerance ? .seek : .none
  }
}
