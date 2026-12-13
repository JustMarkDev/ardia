import AppIntents
import Foundation

public nonisolated struct NewIncognitoTabIntent: AppIntent {
  public static let title: LocalizedStringResource = "New Incognito Tab"
  public static let description = IntentDescription("Opens a tab that isn’t saved to your history or synced.")
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.incognito)
    return .result()
  }
}
