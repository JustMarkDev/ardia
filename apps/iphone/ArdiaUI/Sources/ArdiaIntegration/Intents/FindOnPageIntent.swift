import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppIntent(schema: .browser.findOnPage)
public struct FindOnPageIntent: AppIntent {
  public static let title: LocalizedStringResource = "Find on Page"
  public static let description = IntentDescription("Finds text on a page.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "Text")
  public var searchPhrase: String

  @Parameter(title: "Tab")
  public var tab: TabEntity

  public static var parameterSummary: some ParameterSummary {
    Summary("Find \(\.$searchPhrase) on \(\.$tab)")
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let integration = SystemIntegration.current else { throw IntentFailure.noPage }
    try await integration.find(searchPhrase, in: tab)
    return .result()
  }
}
