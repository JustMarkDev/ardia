import AppIntents
import ArdiaSystem
import Foundation

@AppIntent(schema: .browser.closeTabs)
public struct CloseTabsIntent: AppIntent {
  public static let title: LocalizedStringResource = "Close Tabs"
  public static let description = IntentDescription("Closes the tabs you choose.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

  @Parameter(title: "Tabs")
  public var target: [TabEntity]

  public static var parameterSummary: some ParameterSummary {
    Summary("Close \(\.$target)")
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let integration = SystemIntegration.current else { throw IntentFailure.tabGone }
    let ids = integration.openTabIDs(for: target)
    guard !ids.isEmpty else { throw IntentFailure.tabGone }
    let dialog: IntentDialog =
      if ids.count == 1, let only = integration.openTabEntity(id: ids[0]) {
        "Close \(only.name)?"
      } else {
        "Close ^[\(ids.count) tab](inflect: true)?"
      }
    try await requestConfirmation(actionName: .closeTabs, dialog: dialog)
    _ = integration.closeTabs(ids: ids)
    return .result()
  }
}

extension ConfirmationActionName {
  static var closeTabs: ConfirmationActionName {
    .custom(acceptLabel: "Close", acceptAlternatives: [], denyLabel: "Cancel", denyAlternatives: [], destructive: true)
  }
}
