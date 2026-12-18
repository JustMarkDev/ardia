import Foundation

nonisolated enum VideoDeparture: Equatable {
  case inline
  case attached
  case requested(String)

  var isAway: Bool { self != .inline }

  var requestID: String? {
    if case .requested(let id) = self { return id }
    return nil
  }

  mutating func request(for media: MediaReport?) -> String? {
    guard self == .attached, let media, media.isVideo, media.state == .playing, !media.inPictureInPicture else { return nil }
    let id = UUID().uuidString
    self = .requested(id)
    return id
  }
}
