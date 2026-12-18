#if canImport(UIKit) && canImport(MediaPlayer)
import AVFoundation
import ArdiaDesign
import Foundation
import MediaPlayer

final class NowPlayingBridge {
  private weak var session: WebSession?
  private var targets: [(MPRemoteCommand, Any)] = []
  private var audioCategoryConfigured = false

  init(session: WebSession) {
    self.session = session
    configureAudioSessionIfNeeded()
    let center = MPRemoteCommandCenter.shared()
    bind(center.playCommand, .play)
    bind(center.pauseCommand, .pause)
    bindToggle(center.togglePlayPauseCommand)
    bind(center.skipBackwardCommand, .skipBack)
    bind(center.skipForwardCommand, .skipForward)
  }

  isolated deinit {
    for (command, target) in targets { command.removeTarget(target) }
  }

  func configureAudioSessionIfNeeded() {
    guard !audioCategoryConfigured else { return }
    let audio = AVAudioSession.sharedInstance()
    if audio.category != .playback {
      try? audio.setCategory(.playback, mode: .default)
    }
    audioCategoryConfigured = true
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
      info.playbackState = .stopped
      info.nowPlayingInfo = nil
      return
    }
    let isPlaying = media.state == .playing
    if isPlaying {
      configureAudioSessionIfNeeded()
    }
    var values: [String: Any] = [
      MPMediaItemPropertyTitle: media.title.isEmpty ? tab.state.barHost : media.title,
      MPNowPlayingInfoPropertyElapsedPlaybackTime: media.position,
      MPNowPlayingInfoPropertyPlaybackRate: isPlaying ? media.rate : 0,
      MPNowPlayingInfoPropertyDefaultPlaybackRate: 1.0,
      MPNowPlayingInfoPropertyMediaType: media.isVideo ? MPNowPlayingInfoMediaType.video.rawValue : MPNowPlayingInfoMediaType.audio.rawValue,
    ]
    if !media.artist.isEmpty { values[MPMediaItemPropertyArtist] = media.artist }
    if let duration = media.duration { values[MPMediaItemPropertyPlaybackDuration] = duration }
    info.playbackState = isPlaying ? .playing : .paused
    info.nowPlayingInfo = values
  }

  private func bind(_ command: MPRemoteCommand, _ action: MediaCommand) {
    command.isEnabled = true
    let target = command.addTarget { [weak self] _ in
      Task { @MainActor in
        guard let tab = self?.session?.playingTab ?? self?.session?.liveTab, tab.state.media != nil else { return }
        tab.send(action)
      }
      return .success
    }
    targets.append((command, target))
  }

  private func bindToggle(_ command: MPRemoteCommand) {
    command.isEnabled = true
    let target = command.addTarget { [weak self] _ in
      Task { @MainActor in
        guard let tab = self?.session?.playingTab ?? self?.session?.liveTab, let media = tab.state.media else { return }
        tab.send(media.state == .playing ? .pause : .play)
      }
      return .success
    }
    targets.append((command, target))
  }
}
#endif
