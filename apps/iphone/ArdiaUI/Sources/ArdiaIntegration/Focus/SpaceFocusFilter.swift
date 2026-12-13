import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
public struct SpaceFocusFilter: SetFocusFilterIntent {
  public static let title: LocalizedStringResource = "Set Space"
  public static let description = IntentDescription("Shows one Space while this Focus is on.")

  @Parameter(title: "Space")
  public var space: SpaceEntity?

  public init() {}

  public var displayRepresentation: DisplayRepresentation {
    guard let space else { return DisplayRepresentation(title: "Space") }
    return DisplayRepresentation(title: "\(space.title)", image: DisplayRepresentation.Image(systemName: space.symbol ?? "square.stack"))
  }

  public var appContext: FocusFilterAppContext {
    guard let space else { return FocusFilterAppContext(notificationFilterPredicate: nil) }
    return FocusFilterAppContext(notificationFilterPredicate: NSPredicate(format: "SELF IN %@", [space.id, SystemNotices.downloadsThread]))
  }

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemIntegration.focusChanged(to: space?.id)
    return .result()
  }
}
