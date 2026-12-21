import AppIntents
import Foundation

@AppIntent(schema: .browser.switchTab)
public struct OpenTabIntent: OpenIntent {
  public static let title: LocalizedStringResource = "Open Tab"
  public static let description = IntentDescription("Switches to one of your open tabs.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "Tab")
  public var target: TabEntity

  public static var parameterSummary: some ParameterSummary {
    Summary("Open \(\.$target)")
  }

  public init() {}

  public init(target: TabEntity) {
    self.target = target
  }

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let id = IntentInput.tabID(target.id),
      SystemLinkCenter.shared.openTabs().contains(where: { $0.id.lowercased() == id })
    else { throw IntentFailure.tabGone }
    SystemLinkCenter.shared.deliver(.tab(id: id))
    return .result()
  }
}
