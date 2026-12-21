import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppIntent(schema: .browser.bookmarkURL)
public struct BookmarkURLIntent: AppIntent {
  public static let title: LocalizedStringResource = "Add Bookmark"
  public static let description = IntentDescription("Adds a web page to your bookmarks.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

  @Parameter(title: "URL")
  public var url: URL

  @Parameter(title: "Name")
  public var name: String?

  public static var parameterSummary: some ParameterSummary {
    Summary("Bookmark \(\.$url)") {
      \.$name
    }
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some ReturnsValue<BookmarkEntity?> {
    guard let integration = SystemIntegration.current else { throw IntentFailure.bookmarkNotSaved }
    let clean = try IntentInput.webURL(url)
    return .result(value: try await integration.bookmark(url: clean, name: name))
  }
}
