nonisolated public enum DeckAction: Hashable, Sendable {
  case select(id: String)
  case close(ids: [String])
  case closeCurrent(id: String, next: String)
  case closeAll
  case closeAllPrivate
  case reopenLastClosed
  case moveToSpace(id: String, spaceId: String)
  case move(id: String, before: String?)
  case selectSpace(id: String)
  case setPinned(id: String, pinned: Bool)
  case createGroup(name: String, tabIDs: [String])
  case renameGroup(id: String, name: String)
  case setGroupCollapsed(id: String, collapsed: Bool)
  case addToGroup(id: String, tabIDs: [String])
  case removeFromGroups(tabIDs: [String])
  case ungroup(id: String)
  case tidy(tabIDs: [String])
}
