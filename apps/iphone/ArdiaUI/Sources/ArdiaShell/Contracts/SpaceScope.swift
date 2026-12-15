import Foundation

nonisolated public struct SpaceScope: Hashable, Sendable {
  public static let unsplit = SpaceScope(current: nil, defaultId: nil, known: [])

  public let current: String?
  public let defaultId: String?
  public let known: [String]
  public let assigned: [String: String]

  public init(current: String?, defaultId: String?, known: [String], assigned: [String: String] = [:]) {
    self.current = current
    self.defaultId = defaultId
    self.known = known
    self.assigned = assigned
  }

  public var isSplit: Bool {
    guard let current else { return false }
    return known.contains(current)
  }

  public func space(of tab: CoreTab) -> String? {
    if let assigned = assigned[tab.id] { return assigned }
    if let id = tab.spaceId, known.contains(id) { return id }
    return defaultId
  }

  public func contains(_ tab: CoreTab) -> Bool {
    tab.isPrivate || !isSplit || space(of: tab) == current
  }
}
