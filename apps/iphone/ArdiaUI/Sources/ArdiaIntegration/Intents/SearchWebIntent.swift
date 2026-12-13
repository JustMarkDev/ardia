import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppIntent(schema: .system.searchInApp)
public struct SearchWebIntent: ShowInAppSearchResultsIntent {
  public static let title: LocalizedStringResource = "Search the Web"
  public static let description = IntentDescription("Searches the web.")
  public static let searchScopes: [StringSearchScope] = [.general]
  public static let isDiscoverable = false

  @Parameter(title: "Search")
  public var criteria: StringSearchCriteria

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.search(query: IntentInput.searchQuery(criteria.term)))
    return .result()
  }
}
