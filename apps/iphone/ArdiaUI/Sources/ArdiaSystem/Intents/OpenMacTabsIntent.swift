import AppIntents
import Foundation

public nonisolated struct OpenMacTabsIntent: AppIntent {
  public static let title: LocalizedStringResource = "Open Mac Tabs"
  public static let description = IntentDescription("Shows the tabs, pinned tabs and Spaces from Ardia on your Mac.")
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.macTabs)
    return .result()
  }
}
