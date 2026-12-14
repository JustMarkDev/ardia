#if canImport(UIKit) && canImport(MediaPlayer)
import ArdiaDesign
import Foundation
import MediaPlayer

final class NowPlayingBridge {
  private weak var session: WebSession?
  private var targets: [(MPRemoteCommand, Any)] = []

  init(session: WebSession) {
    self.session = session
    let center = MPRemoteCommandCenter.shared()
    bind(center.playCommand, .play)
    bind(center.pauseCommand, .pause)
    bind(center.skipBackwardCommand, .skipBack)
    bind(center.skipForwardCommand, .skipForward)
  }

  isolated deinit {
    for (command, target) in targets { command.removeTarget(target) }
  }

  func update() {
    let skip = NSNumber(value: session?.mediaPreferences.skipSeconds ?? MediaPreferences.standardSkip)
    let center = MPRemoteCommandCenter.shared()
    if center.skipBackwardCommand.preferredIntervals != [skip] {
      center.skipBackwardCommand.preferredIntervals = [skip]
      center.skipForwardCommand.preferredIntervals = [skip]
    }
    let info = MPNowPlayingInfoCenter.default()
    guard let tab = session?.playingTab ?? session?.liveTab, !tab.isPrivate, tab.state.media != nil, let media = tab.reportedMedia ?? tab.state.media else {
      info.nowPlayingInfo = nil
      return
    }
    var values: [String: Any] = [
      MPMediaItemPropertyTitle: media.title.isEmpty ? tab.state.barHost : media.title,
      MPNowPlayingInfoPropertyElapsedPlaybackTime: media.position,
      MPNowPlayingInfoPropertyPlaybackRate: media.state == .playing ? media.rate : 0,
    ]
    if !media.artist.isEmpty { values[MPMediaItemPropertyArtist] = media.artist }
    if let duration = media.duration { values[MPMediaItemPropertyPlaybackDuration] = duration }
    info.nowPlayingInfo = values
  }

  private func bind(_ command: MPRemoteCommand, _ action: MediaCommand) {
    let target = command.addTarget { [weak self] _ in
      Task { @MainActor in
        guard let tab = self?.session?.playingTab ?? self?.session?.liveTab, tab.state.media != nil else { return }
        tab.send(action)
      }
      return .success
    }
    targets.append((command, target))
  }
}
#endif
