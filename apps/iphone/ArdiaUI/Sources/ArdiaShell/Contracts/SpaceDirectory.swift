import ArdiaDesign
import Observation
import SwiftUI

nonisolated public struct SpaceEntry: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var symbol: String?
  public var emoji: String?
  public var look: SpaceLook

  public init(id: String, name: String, symbol: String? = nil, emoji: String? = nil, look: SpaceLook) {
    self.id = id
    self.name = name
    self.symbol = symbol
    self.emoji = emoji
    self.look = look
  }
}

@MainActor
public protocol SpaceDirectory: AnyObject, Observable {
  var spaces: [SpaceEntry] { get }
  var currentSpaceID: String? { get }
  func scope(for tabs: [CoreTab]) -> SpaceScope
  func selectSpace(id: String)
}

extension SpaceDirectory {
  public var currentSpace: SpaceEntry? {
    let spaces = spaces
    let current = currentSpaceID
    return spaces.first { $0.id == current } ?? spaces.first
  }

  public func tabs(in snapshot: CoreTabsSnapshot, incognito: Bool) -> [CoreTab] {
    if incognito { return snapshot.tabs.filter(\.isPrivate) }
    let scope = scope(for: snapshot.tabs)
    return snapshot.tabs.filter { !$0.isPrivate && scope.contains($0) }
  }
}

public nonisolated protocol SpaceIdleSource: AnyObject, Sendable {
  func idle(limit: Int, space: String?) async -> OmniboxIdle
}

nonisolated extension EnvironmentValues {
  @Entry public var spaceDirectory: (any SpaceDirectory)?
}
