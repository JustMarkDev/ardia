import Foundation

nonisolated public enum TalkToMeDownload: Equatable, Sendable {
  case checking
  case absent(bytes: Int?)
  case downloading(Double)
  case ready(bytes: Int?)
  case failed(String)
}

nonisolated public enum TalkToMeCopy {
  public static func footer(isOn: Bool, download: TalkToMeDownload) -> String {
    var parts = [String(localized: "When an answer is done, the bar at its end plays it out loud, or hold your iPhone to your ear to listen. Phonon, an on-device voice, speaks it on this iPhone, and nothing you hear leaves it.")]
    switch download {
    case .ready:
      break
    case .absent(let bytes?) where !isOn:
      parts.append(String(localized: "Turning it on downloads the voice (\(size(bytes)))."))
    default:
      if !isOn { parts.append(String(localized: "Turning it on downloads the voice.")) }
    }
    parts.append(String(localized: "English only for now: answers in other languages aren’t read aloud."))
    return parts.joined(separator: " ")
  }

  public static func size(_ bytes: Int) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
  }
}
