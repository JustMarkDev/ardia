import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppIntent(schema: .browser.openURLInTab)
public struct OpenURLInTabIntent: AppIntent {
  public static let title: LocalizedStringResource = "Open URL in Tab"
  public static let description = IntentDescription("Opens a web page in one of your tabs.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "URL")
  public var url: URL

  @Parameter(title: "Tab")
  public var tab: TabEntity

  public static var parameterSummary: some ParameterSummary {
    Summary("Open \(\.$url) in \(\.$tab)")
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let integration = SystemIntegration.current else {
      SystemLinkCenter.shared.deliver(.open(url: try IntentInput.webURL(url)))
      return .result()
    }
    try integration.load(url, inTab: tab)
    return .result()
  }
}
