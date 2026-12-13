nonisolated public struct DeckSnapshot: Hashable, Sendable {
  public var tabs: [DeckTab]
  public var selectedId: String?
  public var spaces: [DeckSpace]
  public var currentSpaceId: String?
  public var canReopen: Bool
  public var syncOn: Bool
  public var devices: [String]
  public var canUnpin: Bool

  public init(
    tabs: [DeckTab] = [],
    selectedId: String? = nil,
    spaces: [DeckSpace] = [],
    currentSpaceId: String? = nil,
    canReopen: Bool = false,
    syncOn: Bool = false,
    devices: [String] = [],
    canUnpin: Bool = true
  ) {
    self.tabs = tabs
    self.selectedId = selectedId
    self.spaces = spaces
    self.currentSpaceId = currentSpaceId
    self.canReopen = canReopen
    self.syncOn = syncOn
    self.devices = devices
    self.canUnpin = canUnpin
  }

  public var currentSpace: DeckSpace? {
    spaces.first { $0.id == currentSpaceId } ?? spaces.first
  }

  public var currentSpaceIndex: Int {
    spaces.firstIndex { $0.id == currentSpace?.id } ?? 0
  }

  public func tabs(on side: DeckSide, space: String? = nil) -> [DeckTab] {
    switch side {
    case .incognito:
      return tabs.filter(\.isPrivate)
    case .normal:
      let wanted = space ?? currentSpace?.id
      return tabs.filter { !$0.isPrivate && (spaces.isEmpty || ($0.spaceId ?? spaces.first?.id) == wanted) }
    }
  }

  public var privateCount: Int { tabs.count(where: \.isPrivate) }
}
