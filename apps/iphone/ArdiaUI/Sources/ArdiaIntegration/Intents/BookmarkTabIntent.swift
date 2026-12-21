import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppIntent(schema: .browser.bookmarkTab)
public struct BookmarkTabIntent: AppIntent {
  public static let title: LocalizedStringResource = "Bookmark Tab"
  public static let description = IntentDescription("Adds a tab to your bookmarks.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

  @Parameter(title: "Tab")
  public var tab: TabEntity

  @Parameter(title: "Name")
  public var name: String?

  public static var parameterSummary: some ParameterSummary {
    Summary("Bookmark \(\.$tab)") {
      \.$name
    }
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some ReturnsValue<BookmarkEntity?> {
    guard let integration = SystemIntegration.current else { throw IntentFailure.bookmarkNotSaved }
    return .result(value: try await integration.bookmark(tab: tab, name: name))
  }
}
