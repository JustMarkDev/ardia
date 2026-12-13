#if canImport(UIKit) && canImport(AuthenticationServices) && canImport(WebKit)
import AVFoundation
import Foundation
import Observation
import UIKit

@MainActor
@Observable
public final class TalkToMe {
  public static let shared = TalkToMe()

  static let onKey = "ArdiaTalkToMeOn"
  static let voiceKey = "ArdiaTalkToMeVoice"
  static let speedKey = "ArdiaTalkToMeSpeed"

  public struct Voice: Identifiable, Equatable {
    public var id: String
    public var accent: String
  }

  public static let voices = [
    Voice(id: "Harper", accent: String(localized: "American")),
    Voice(id: "Juniper", accent: String(localized: "American")),
    Voice(id: "Miles", accent: String(localized: "American")),
    Voice(id: "Preston", accent: String(localized: "American")),
    Voice(id: "Maeve", accent: String(localized: "British")),
    Voice(id: "Hugh", accent: String(localized: "British")),
  ]
  static let defaultVoice = "Harper"
  public static let speeds: [Double] = [0.8, 0.9, 1, 1.1, 1.25, 1.5]

  public var isOn: Bool {
    didSet {
      guard isOn != oldValue else { return }
      UserDefaults.standard.set(isOn, forKey: Self.onKey)
      if isOn { startDownloadIfNeeded() } else { close() }
    }
  }

  public var voice: String {
    didSet {
      UserDefaults.standard.set(voice, forKey: Self.voiceKey)
    }
  }

  public var speed: Double {
    didSet {
      UserDefaults.standard.set(speed, forKey: Self.speedKey)
      speaker?.rate = Float(speed)
    }
  }

  public private(set) var download: TalkToMeDownload = .checking
  public private(set) var listening = EarListening()
  private(set) var listeningSessionID: UUID?
  public private(set) var isPreparing = false
  public private(set) var spokenFraction: Double = 0
  public private(set) var sampling: String?

  @ObservationIgnored private let speakerLoad = TalkSpeakerLoad()
  @ObservationIgnored private var downloadTask: Task<Void, Never>?
  @ObservationIgnored private var downloadID: UUID?
  @ObservationIgnored private let proximity = ProximityFeed()
  @ObservationIgnored private var blocks: [String] = []
  @ObservationIgnored private var answer = ""
  @ObservationIgnored private var countedRead = false
  @ObservationIgnored private let readings = TalkReadings()
  @ObservationIgnored private let audioSession = TalkAudioSession {
    try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
  }
  @ObservationIgnored private var observers: [any NSObjectProtocol] = []

  private var speaker: (any TalkVoice)? { speakerLoad.speaker }

  private init() {
    let defaults = UserDefaults.standard
    isOn = defaults.bool(forKey: Self.onKey)
    let saved = defaults.string(forKey: Self.voiceKey) ?? Self.defaultVoice
    voice = Self.voices.contains { $0.id == saved } ? saved : Self.defaultVoice
    let savedSpeed = defaults.double(forKey: Self.speedKey)
    speed = Self.speeds.contains(savedSpeed) ? savedSpeed : 1
    watchAudio()
    proximity.onChange = { [weak self] near in self?.proximityChanged(near) }
    refresh()
  }

  public var isSupported: Bool { TalkVoices.isAvailable }

  public var isReady: Bool {
    if case .ready = download { return true }
    return false
  }

  public var isNear: Bool { listening.isNear }

  public func offersListening(_ session: ResearchSession) -> Bool {
    isOn && isReady && session.phase == .done && SpokenAnswer.isReadable(session.answer)
  }

  public func isListening(to session: ResearchSession) -> Bool {
    listeningSessionID == session.id
  }

  public func refresh() {
    guard downloadTask == nil else { return }
    if case .failed = download { return }
    if let installed = VoiceDownload.installed() {
      download = .ready(bytes: Self.folderSize(installed))
      if isOn, speaker == nil { prepareSpeaker() }
      return
    }
    VoiceDownload.removeOutdated()
    download = .absent(bytes: VoiceDownload.bytes)
    if isOn { startDownloadIfNeeded() }
  }

  func startDownloadIfNeeded() {
    switch download {
    case .absent, .failed: startDownload()
    case .ready: prepareSpeaker()
    case .checking, .downloading: break
    }
  }

  public func startDownload() {
    guard downloadTask == nil, isSupported else { return }
    let id = UUID()
    downloadID = id
    download = .downloading(0)
    downloadTask = Task { await runDownload(id) }
  }

  public func cancelDownload() {
    downloadTask?.cancel()
    downloadTask = nil
    downloadID = nil
    isOn = false
    download = .absent(bytes: VoiceDownload.bytes)
    refresh()
  }

  public func removeDownload() {
    close()
    speakerLoad.cancel()
    downloadTask?.cancel()
    downloadTask = nil
    downloadID = nil
    isOn = false
    VoiceDownload.remove()
    download = .absent(bytes: VoiceDownload.bytes)
  }

  private func runDownload(_ id: UUID) async {
    do {
      try await VoiceDownload.fetch { [weak self] fraction in
        Task { @MainActor in self?.downloaded(fraction, of: id) }
      }
      try Task.checkCancellation()
      guard downloadID == id else { return }
      guard let installed = VoiceDownload.installed() else { throw VoiceDownload.Problem.noModels }
      downloadTask = nil
      downloadID = nil
      download = .ready(bytes: Self.folderSize(installed))
      if isOn { prepareSpeaker() }
    } catch {
      guard !Task.isCancelled, downloadID == id else { return }
      downloadTask = nil
      downloadID = nil
      download = .failed(Self.downloadProblem(error))
    }
  }

  private func downloaded(_ fraction: Double, of id: UUID) {
    guard downloadID == id, case .downloading = download else { return }
    download = .downloading(fraction)
  }

  static func downloadProblem(_ error: any Error) -> String {
    if (error as? URLError) != nil || (error as NSError).domain == NSURLErrorDomain {
      return String(localized: "Couldn’t download the voice. Check your connection and try again.")
    }
    return String(localized: "Couldn’t download the voice. Try again in a moment.")
  }

  public func watch(_ session: ResearchSession) {
    guard isOn, isReady else { return }
    if listeningSessionID != session.id {
      close()
      listeningSessionID = session.id
      listening = EarListening()
      countedRead = false
      spokenFraction = 0
      prepareSpeaker()
      proximity.start()
    }
    answerChanged(session)
  }

  func answerChanged(_ session: ResearchSession) {
    guard listeningSessionID == session.id else { return }
    if session.answer != answer, !answer.isEmpty {
      readings.cancel()
      isPreparing = false
      speaker?.stop()
      audioSession.deactivate()
      listening.reset()
      countedRead = false
      spokenFraction = 0
      blocks = []
      answer = ""
    }
    guard session.phase == .done else { return }
    guard offersListening(session) else { return close(session) }
    guard session.answer != answer else { return }
    answer = session.answer
    blocks = SpokenAnswer.blocks(session.answer)
    perform(listening.answerReady())
  }

  public func toggleSpeaker(_ session: ResearchSession) {
    guard listeningSessionID == session.id else { return }
    perform(listening.toggleSpeaker())
  }

  public func close(_ session: ResearchSession) {
    guard listeningSessionID == session.id else { return }
    close()
  }

  public func close() {
    proximity.stop()
    listeningSessionID = nil
    listening = EarListening()
    blocks = []
    answer = ""
    spokenFraction = 0
    stop()
  }

  public func sample(_ name: String) {
    guard isReady else { return }
    stop()
    voice = name
    sampling = name
    Task {
      do {
        let speaker = try await loadSpeaker()
        guard sampling == name else { return }
        try await speaker.setVoice(name)
        guard sampling == name else { return }
        guard route(.speaker) else { return sampling = nil }
        speaker.play([String(localized: "Hi, I’m \(name). I’ll read your Browse for Me answers aloud.")], from: 0)
      } catch {
        sampling = nil
      }
    }
  }

  public func stop() {
    readings.cancel()
    isPreparing = false
    sampling = nil
    speaker?.stop()
    if listening.isPlaying { listening.routeFailed() }
    audioSession.deactivate()
  }

  private func proximityChanged(_ near: Bool) {
    perform(listening.proximity(isNear: near))
  }

  private func perform(_ command: EarListening.Command) {
    switch command {
    case .none:
      return
    case .start:
      speak(from: 0)
    case .resume(let output):
      guard let speaker, speaker.isSpeaking else { return speak(from: 0) }
      guard route(output) else { return listening.routeFailed() }
      speaker.resume()
    case .reroute(let output):
      guard route(output) else { return listening.routeFailed() }
    case .pause:
      speaker?.pause()
      audioSession.deactivate()
    }
  }

  private func speak(from index: Int) {
    let id = listeningSessionID
    let texts = blocks
    isPreparing = speaker == nil
    readings.start(
      load: { try await self.loadSpeaker() },
      setVoice: { try await $0.setVoice(self.voice) },
      settled: { self.isPreparing = false },
      play: { speaker in
        guard self.listeningSessionID == id, self.listening.isPlaying, let current = self.listening.output else { return }
        guard self.route(current) else { return self.listening.routeFailed() }
        speaker.play(texts, from: index)
      },
      failed: {
        guard self.listeningSessionID == id else { return }
        self.listening.routeFailed()
        self.audioSession.deactivate()
      }
    )
  }

  private func prepareSpeaker() {
    guard speaker == nil, !speakerLoad.isLoading else { return }
    Task { _ = try? await loadSpeaker() }
  }

  private func loadSpeaker() async throws -> any TalkVoice {
    try await speakerLoad.load(
      input: {
        guard let directory = modelsDirectory() else { throw CancellationError() }
        return (directory: directory, voice: voice)
      },
      make: { input in
        try await TalkVoices.load(models: input.directory, voice: input.voice)
      },
      configure: { self.configure($0) }
    )
  }

  private func configure(_ made: any TalkVoice) {
    made.rate = Float(speed)
    made.onFinished = { [weak self] in self?.finishedSpeaking() }
    made.onProgress = { [weak self] fraction in self?.progressed(fraction) }
    made.onFirstAudio = { [weak self] _ in self?.firstAudio() }
    made.onFailure = { [weak self] _ in self?.failed() }
  }

  private func finishedSpeaking() {
    if sampling != nil {
      sampling = nil
      audioSession.deactivate()
      return
    }
    guard listeningSessionID != nil else { return }
    listening.finished()
    spokenFraction = 1
    audioSession.deactivate()
  }

  private func progressed(_ fraction: Double) {
    guard sampling == nil, listeningSessionID != nil else { return }
    spokenFraction = fraction
  }

  private func firstAudio() {
    guard listeningSessionID != nil, sampling == nil, !countedRead else { return }
    countedRead = true
  }

  private func failed() {
    stop()
  }

  private func route(_ output: ListeningOutput) -> Bool {
    let audio = AVAudioSession.sharedInstance()
    return audioSession.route {
      switch output {
      case .earpiece:
        try audio.setCategory(.playAndRecord, mode: .spokenAudio, options: [.allowBluetoothHFP])
        try audio.overrideOutputAudioPort(.none)
      case .speaker:
        try audio.setCategory(.playback, mode: .spokenAudio, options: [.duckOthers, .interruptSpokenAudioAndMixWithOthers])
      }
      try audio.setActive(true)
    } onFailure: { _ in
      speaker?.pause()
    }
  }

  private func watchAudio() {
    let center = NotificationCenter.default
    if #available(iOS 27, *) {
      observers.append(center.addObserver(forName: AVAudioSession.didBecomeInactiveNotification, object: nil, queue: .main) { [weak self] note in
        let context = note.userInfo?[AVAudioSession.deactivationContextKey] as? AVAudioSession.DeactivationContext
        let bySystem = context?.source != .app
        MainActor.assumeIsolated { if bySystem { self?.interrupted() } }
      })
    } else {
      observers.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
        let began = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init) == .began
        MainActor.assumeIsolated { if began { self?.interrupted() } }
      })
    }
    observers.append(center.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] note in
      let lost = (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt).flatMap(AVAudioSession.RouteChangeReason.init) == .oldDeviceUnavailable
      MainActor.assumeIsolated { if lost { self?.interrupted() } }
    })
    observers.append(center.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.servicesReset() }
    })
    observers.append(center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.wentToBackground() }
    })
    observers.append(center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.cameToForeground() }
    })
  }

  private func interrupted() {
    if sampling != nil { return stop() }
    guard listening.isPlaying else { return }
    speaker?.pause()
    listening.routeFailed()
    audioSession.deactivate()
  }

  private func wentToBackground() {
    interrupted()
    proximity.stop()
    perform(listening.proximity(isNear: false))
  }

  private func cameToForeground() {
    guard listeningSessionID != nil else { return }
    proximity.start()
  }

  private func servicesReset() {
    stop()
    speakerLoad.cancel()
  }

  private func modelsDirectory() -> URL? {
    VoiceDownload.installed()
  }

  static func folderSize(_ url: URL) -> Int? {
    guard let files = FileManager.default.enumerator(at: url, includingPropertiesForKeys: [.totalFileAllocatedSizeKey, .isRegularFileKey]) else { return nil }
    var total = 0
    for case let file as URL in files {
      let values = try? file.resourceValues(forKeys: [.totalFileAllocatedSizeKey, .isRegularFileKey])
      if values?.isRegularFile == true { total += values?.totalFileAllocatedSize ?? 0 }
    }
    return total
  }
}
#endif
