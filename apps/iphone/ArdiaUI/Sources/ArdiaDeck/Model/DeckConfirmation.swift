nonisolated public enum DeckConfirmation: Hashable, Sendable, Identifiable {
  case closeAll(count: Int, includesIncognito: Bool)
  case closeIncognito

  public var id: String {
    switch self {
    case .closeAll(let count, let incognito): "closeAll:\(count):\(incognito)"
    case .closeIncognito: "closeIncognito"
    }
  }

  public var title: String {
    switch self {
    case .closeAll(let count, _): count == 1 ? "Close 1 Tab?" : "Close \(count) Tabs?"
    case .closeIncognito: "Close Incognito Tabs?"
    }
  }

  public var message: String? {
    switch self {
    case .closeAll(_, let incognito): incognito ? "Incognito tabs aren’t saved." : nil
    case .closeIncognito: "Their pages, cookies and history are cleared."
    }
  }

  public var button: String {
    switch self {
    case .closeAll(let count, _): count == 1 ? "Close Tab" : "Close All Tabs"
    case .closeIncognito: "Close Incognito Tabs"
    }
  }
}
