import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
public struct OpenSpaceIntent: OpenIntent {
  public static let title: LocalizedStringResource = "Open Space"
  public static let description = IntentDescription("Shows the tabs in one of your Spaces.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "Space")
  public var target: SpaceEntity

  public static var parameterSummary: some ParameterSummary {
    Summary("Open \(\.$target)")
  }

  public init() {}

  public init(target: SpaceEntity) {
    self.target = target
  }

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let integration = SystemIntegration.current else { throw IntentFailure.spaceGone }
    try integration.show(spaceID: target.id)
    return .result()
  }
}
