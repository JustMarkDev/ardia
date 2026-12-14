import AppIntents
import Foundation

public nonisolated struct OpenMacTabsIntent: AppIntent {
  public static let title: LocalizedStringResource = "Open Synced Tabs"
  public static let description = IntentDescription("Shows the tabs, pinned tabs and Spaces synced from Ardia on your computer.")
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.macTabs)
    return .result()
  }
}
