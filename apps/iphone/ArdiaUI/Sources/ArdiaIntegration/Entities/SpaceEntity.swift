import AppIntents
import ArdiaSystem
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppEntity(schema: .browser.tabGroup)
public struct SpaceEntity {
  public static let defaultQuery = SpaceEntityQuery()

  public let id: String

  @Property(title: "Name")
  public var title: String

  public var symbol: String?

  public init(_ space: IntentSpace) {
    id = space.id
    title = space.name
    symbol = space.symbol
  }

  public var displayRepresentation: DisplayRepresentation {
    DisplayRepresentation(title: "\(title)", image: DisplayRepresentation.Image(systemName: symbol ?? "square.stack"))
  }
}

@available(iOS 27.0, macOS 27.0, *)
public nonisolated struct SpaceEntityQuery: EntityStringQuery {
  public init() {}

  @MainActor
  public func entities(for identifiers: [SpaceEntity.ID]) async throws -> [SpaceEntity] {
    IntentSpace.known(identifiers, in: SystemIntegration.current?.spaces() ?? []).map(SpaceEntity.init)
  }

  @MainActor
  public func suggestedEntities() async throws -> [SpaceEntity] {
    guard let integration = SystemIntegration.current, integration.revealsBrowsingData else { return [] }
    return integration.spaces().map(SpaceEntity.init)
  }

  @MainActor
  public func entities(matching string: String) async throws -> [SpaceEntity] {
    guard let integration = SystemIntegration.current, integration.revealsBrowsingData else { return [] }
    return IntentSpace.matching(string, in: integration.spaces()).map(SpaceEntity.init)
  }
}
