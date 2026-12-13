nonisolated public enum DeckAction: Hashable, Sendable {
  case select(id: String)
  case close(ids: [String])
  case closeAll
  case closeAllPrivate
  case reopenLastClosed
  case moveToSpace(id: String, spaceId: String)
  case move(id: String, before: String?)
  case selectSpace(id: String)
  case setPinned(id: String, pinned: Bool)
}
