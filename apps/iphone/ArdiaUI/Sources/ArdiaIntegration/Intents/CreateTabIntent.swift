import AppIntents
import ArdiaSystem
import Foundation

@AppIntent(schema: .browser.createTab)
public struct CreateTabIntent: AppIntent {
  public static let title: LocalizedStringResource = "New Tab"
  public static let description = IntentDescription("Opens a new tab, with a web page if you choose one.")
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "URL")
  public var url: URL?

  @Parameter(title: "Incognito", default: false)
  public var isPrivate: Bool

  public static var parameterSummary: some ParameterSummary {
    Summary("Open \(\.$url) in a new tab") {
      \.$isPrivate
    }
  }

  public init() {}

  public init(url: URL?, isPrivate: Bool) {
    self.url = url
    self.isPrivate = isPrivate
  }

  @MainActor
  public func perform() async throws -> some ReturnsValue<TabEntity?> {
    guard let integration = SystemIntegration.current else {
      if let url, !isPrivate {
        SystemLinkCenter.shared.deliver(.open(url: try IntentInput.webURL(url)))
      } else {
        SystemLinkCenter.shared.deliver(isPrivate ? .incognito : .search(query: nil))
      }
      return .result(value: nil)
    }
    return .result(value: try integration.createTab(url: url, isPrivate: isPrivate))
  }
}
