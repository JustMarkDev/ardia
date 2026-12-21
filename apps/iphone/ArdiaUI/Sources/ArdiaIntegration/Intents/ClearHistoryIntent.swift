import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppIntent(schema: .browser.clearHistory)
public struct ClearHistoryIntent: AppIntent {
  public static let title: LocalizedStringResource = "Clear History"
  public static let description = IntentDescription("Clears your browsing history and cached files.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

  @Parameter(title: "Time Frame", default: .today)
  public var timeFrame: HistoryTimeFrame

  public static var parameterSummary: some ParameterSummary {
    Summary("Clear history from \(\.$timeFrame)")
  }

  public init() {}

  public init(timeFrame: HistoryTimeFrame) {
    self.timeFrame = timeFrame
  }

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let integration = SystemIntegration.current else { throw IntentFailure.historyNotCleared }
    try await requestConfirmation(actionName: .clearHistory, dialog: Self.dialog(timeFrame))
    try await integration.clear(timeFrame.span)
    return .result()
  }

  static func dialog(_ timeFrame: HistoryTimeFrame) -> IntentDialog {
    switch timeFrame {
    case .lastHour: "Clear history from the last hour?"
    case .today: "Clear history from today?"
    case .todayAndYesterday: "Clear history from today and yesterday?"
    case .allTime: "Clear all history?"
    }
  }
}

@available(iOS 27.0, macOS 27.0, *)
extension ConfirmationActionName {
  static var clearHistory: ConfirmationActionName {
    .custom(acceptLabel: "Clear History", acceptAlternatives: [], denyLabel: "Cancel", denyAlternatives: [], destructive: true)
  }
}
