import AppIntents
import ArdiaSystem
import Foundation

public struct SummarizePageIntent: AppIntent {
  public static let title: LocalizedStringResource = "Summarize Page"
  public static let description = IntentDescription("Summarizes the page you’re reading, or one of your open tabs.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication
  public static let supportedModes: IntentModes = .background

  @Parameter(title: "Tab")
  public var target: TabEntity?

  public static var parameterSummary: some ParameterSummary {
    Summary("Summarize \(\.$target)")
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some ReturnsValue<String> & ProvidesDialog & ShowsSnippetIntent {
    guard let integration = SystemIntegration.current, let summarize = integration.summarizePage else { throw IntentFailure.noPage }
    let tab = try integration.summaryTarget(target)
    switch await summarize(tab.id) {
    case .summary(let text):
      return .result(
        value: text,
        dialog: IntentDialog(full: "\(text)", supporting: "Here’s a summary of \(tab.name)."),
        snippetIntent: PageSummarySnippetIntent(tab: tab, summary: text))
    case .notLoaded:
      throw IntentFailure.pageNotLoaded
    case .unavailable(let message):
      throw IntentFailure.summaryUnavailable(message)
    }
  }
}
