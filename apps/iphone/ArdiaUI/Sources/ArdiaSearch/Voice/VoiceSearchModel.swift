import Foundation
import Observation
#if canImport(Speech) && os(iOS)
import AVFoundation
import Speech
#endif

nonisolated public enum VoiceAvailability {
  public static var isAvailable: Bool {
    #if canImport(Speech) && os(iOS)
    SFSpeechRecognizer()?.isAvailable == true
    #else
    false
    #endif
  }
}

nonisolated public enum VoicePhase: Hashable, Sendable {
  case idle
  case requesting
  case listening
  case finished
  case denied
  case unavailable(VoiceProblem)
}

nonisolated public enum VoiceProblem: Hashable, Sendable {
  case language
  case dictation
  case silence

  public var message: String {
    switch self {
    case .language: "Dictation is unavailable in your language."
    case .dictation: "Speech dictation is unavailable."
    case .silence: "Ardia couldn’t hear anything. Try again."
    }
  }
}

@Observable
final class VoiceSearchModel {
  static let silenceTimeout: Duration = .milliseconds(1600)
  static let firstWordsGrace: Duration = .seconds(4)
  static let longestTranscript = 2048

  private(set) var phase = VoicePhase.idle
  private(set) var transcript = ""
  private(set) var level: Double = 0

  #if canImport(Speech) && os(iOS)
  @ObservationIgnored private var recognizer: SFSpeechRecognizer?
  @ObservationIgnored private var request: SFSpeechAudioBufferRecognitionRequest?
  @ObservationIgnored private var task: SFSpeechRecognitionTask?
  @ObservationIgnored private let engine = AVAudioEngine()
  #endif
  @ObservationIgnored private var silence: Task<Void, Never>?

  func start() async {
    #if canImport(Speech) && os(iOS)
    phase = .requesting
    transcript = ""
    let speech = await withCheckedContinuation { continuation in
      SFSpeechRecognizer.requestAuthorization { @Sendable status in continuation.resume(returning: status) }
    }
    let microphone = await AVAudioApplication.requestRecordPermission()
    guard speech == .authorized, microphone else {
      phase = .denied
      return
    }
    guard let recognizer = SFSpeechRecognizer() else {
      phase = .unavailable(.language)
      return
    }
    guard recognizer.isAvailable else {
      phase = .unavailable(.dictation)
      return
    }
    self.recognizer = recognizer
    do {
      try begin(with: recognizer)
      phase = .listening
      armSilence(after: Self.firstWordsGrace)
    } catch {
      stopAudio()
      phase = .unavailable(.dictation)
    }
    #else
    phase = .unavailable(.dictation)
    #endif
  }

  func stop() {
    silence?.cancel()
    #if canImport(Speech) && os(iOS)
    request?.endAudio()
    stopAudio()
    #endif
    if case .listening = phase {
      phase = transcript.isEmpty ? .unavailable(.silence) : .finished
    }
  }

  func cancel() {
    silence?.cancel()
    #if canImport(Speech) && os(iOS)
    task?.cancel()
    stopAudio()
    #endif
    phase = .idle
  }

  private func armSilence(after delay: Duration) {
    silence?.cancel()
    silence = Task { [weak self] in
      try? await Task.sleep(for: delay)
      guard !Task.isCancelled else { return }
      self?.stop()
    }
  }

  #if canImport(Speech) && os(iOS)
  private func begin(with recognizer: SFSpeechRecognizer) throws {
    let session = AVAudioSession.sharedInstance()
    try session.setCategory(.record, mode: .measurement, options: .duckOthers)
    try session.setActive(true, options: .notifyOthersOnDeactivation)
    let request = SFSpeechAudioBufferRecognitionRequest()
    request.shouldReportPartialResults = true
    request.requiresOnDeviceRecognition = recognizer.supportsOnDeviceRecognition
    request.addsPunctuation = false
    self.request = request
    let input = engine.inputNode
    let format = input.outputFormat(forBus: 0)
    nonisolated(unsafe) let tapRequest = request
    let meter = LevelMeter()
    input.installTap(onBus: 0, bufferSize: 1024, format: format) { @Sendable [weak self] buffer, _ in
      tapRequest.append(buffer)
      guard meter.admit(at: .now) else { return }
      let level = Self.level(of: buffer)
      Task { @MainActor in self?.level = level }
    }
    engine.prepare()
    try engine.start()
    task = recognizer.recognitionTask(with: request) { @Sendable [weak self] result, error in
      let text = result?.bestTranscription.formattedString
      let final = result?.isFinal == true || error != nil
      Task { @MainActor in self?.receive(text: text, final: final) }
    }
  }

  private func receive(text: String?, final: Bool) {
    if let text, !text.isEmpty {
      transcript = String(text.prefix(Self.longestTranscript))
      armSilence(after: Self.silenceTimeout)
    }
    if final, case .listening = phase { stop() }
  }

  private func stopAudio() {
    if engine.isRunning {
      engine.stop()
      engine.inputNode.removeTap(onBus: 0)
    }
    task = nil
    request = nil
    try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
  }

  nonisolated private static func level(of buffer: AVAudioPCMBuffer) -> Double {
    guard let channel = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return 0 }
    var sum: Float = 0
    for index in 0..<Int(buffer.frameLength) { sum += channel[index] * channel[index] }
    let rms = (sum / Float(buffer.frameLength)).squareRoot()
    return Double(min(max(rms * 12, 0), 1))
  }
  #endif
}
