import Foundation

@MainActor public protocol TalkVoice: AnyObject, Sendable {
  var isSpeaking: Bool { get }
  var rate: Float { get set }
  var onFinished: (() -> Void)? { get set }
  var onProgress: ((Double) -> Void)? { get set }
  var onFirstAudio: ((Duration) -> Void)? { get set }
  var onFailure: ((String) -> Void)? { get set }
  func setVoice(_ name: String) async throws
  func play(_ texts: [String], from index: Int)
  func pause()
  func resume()
  func stop()
}

nonisolated public enum TalkVoiceProblem: Error, Equatable {
  case unavailable
}

public enum TalkVoices {
  public static var isAvailable: Bool {
    #if canImport(PhononTTS)
    true
    #else
    false
    #endif
  }

  public static func load(models: URL, voice: String) async throws -> any TalkVoice {
    #if canImport(PhononTTS)
    try await TalkSpeaker.load(models: models, voice: voice)
    #else
    throw TalkVoiceProblem.unavailable
    #endif
  }
}
