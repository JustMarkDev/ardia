import ArdiaShell

nonisolated public enum DeckGroupEditor: Hashable, Sendable, Identifiable {
  case create(tabIDs: [String], suggested: String)
  case rename(id: String, current: String)

  public var id: String {
    switch self {
    case .create(let tabIDs, _): "create:" + tabIDs.joined(separator: ",")
    case .rename(let id, _): "rename:" + id
    }
  }

  public var title: String {
    switch self {
    case .create: TabGroupCopy.newGroupTitle
    case .rename: TabGroupCopy.renameTitle
    }
  }

  public var initialName: String {
    switch self {
    case .create(_, let suggested): suggested
    case .rename(_, let current): current
    }
  }

  public var confirm: String {
    switch self {
    case .create: TabGroupCopy.create
    case .rename: TabGroupCopy.save
    }
  }
}

nonisolated public enum DeckGroupCommand: Hashable, Sendable {
  case new
  case add(String)
  case remove
}
