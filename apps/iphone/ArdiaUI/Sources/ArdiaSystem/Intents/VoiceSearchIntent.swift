import AppIntents
import Foundation

public nonisolated struct VoiceSearchIntent: AppIntent {
  public static let title: LocalizedStringResource = "Voice Search"
  public static let description = IntentDescription("Opens Ardia and starts listening for your search.")
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.voiceSearch)
    return .result()
  }
}
