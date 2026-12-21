import AppIntents
import ArdiaSystem
import Foundation

@AppIntent(schema: .browser.openBookmark)
public struct OpenBookmarkIntent: OpenIntent {
  public static let title: LocalizedStringResource = "Open Bookmark"
  public static let description = IntentDescription("Opens one of your bookmarks.")
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "Tab")
  public var tab: TabEntity?

  @Parameter(title: "Bookmark")
  public var target: BookmarkEntity

  public static var parameterSummary: some ParameterSummary {
    Summary("Open \(\.$target)") {
      \.$tab
    }
  }

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let integration = SystemIntegration.current else { throw IntentFailure.bookmarkGone }
    try await integration.open(bookmarkID: target.id, inTab: tab)
    return .result()
  }
}
