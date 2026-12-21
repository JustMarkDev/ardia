import AppIntents
import Foundation

public nonisolated struct TabEntityQuery: EntityStringQuery {
  public static let matchLimit = 50
  public static let suggestionLimit = 12

  let center: SystemLinkCenter?

  public init() {
    center = nil
  }

  init(center: SystemLinkCenter) {
    self.center = center
  }

  @MainActor
  public func entities(for identifiers: [TabEntity.ID]) async throws -> [TabEntity] {
    let wanted = Set(identifiers.compactMap(IntentInput.tabID))
    let center = center ?? .shared
    return center.openTabs().filter { wanted.contains($0.id.lowercased()) }.map(center.entity)
  }

  @MainActor
  public func suggestedEntities() async throws -> [TabEntity] {
    let center = center ?? .shared
    guard center.revealsBrowsingData else { return [] }
    return TabRanking.recent(center.openTabs(), limit: Self.suggestionLimit).map(center.entity)
  }

  @MainActor
  public func entities(matching string: String) async throws -> [TabEntity] {
    let center = center ?? .shared
    guard center.revealsBrowsingData else { return [] }
    return TabRanking.matching(string, in: center.openTabs(), limit: Self.matchLimit).map(center.entity)
  }
}
