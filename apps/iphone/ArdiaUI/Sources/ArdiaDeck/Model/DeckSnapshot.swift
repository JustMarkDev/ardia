import ArdiaShell

nonisolated public struct DeckSnapshot: Hashable, Sendable {
  public var tabs: [DeckTab]
  public var stack: [String]
  public var selectedId: String?
  public var spaces: [DeckSpace]
  public var currentSpaceId: String?
  public var defaultSpaceId: String?
  public var canReopen: Bool
  public var syncOn: Bool
  public var devices: [String]
  public var canUnpin: Bool
  public var groups: [TabGroupEntry]

  public init(
    tabs: [DeckTab] = [],
    stack: [String] = [],
    selectedId: String? = nil,
    spaces: [DeckSpace] = [],
    currentSpaceId: String? = nil,
    defaultSpaceId: String? = nil,
    canReopen: Bool = false,
    syncOn: Bool = false,
    devices: [String] = [],
    canUnpin: Bool = true,
    groups: [TabGroupEntry] = []
  ) {
    self.tabs = tabs
    self.stack = stack
    self.selectedId = selectedId
    self.spaces = spaces
    self.currentSpaceId = currentSpaceId
    self.defaultSpaceId = defaultSpaceId
    self.canReopen = canReopen
    self.syncOn = syncOn
    self.devices = devices
    self.canUnpin = canUnpin
    self.groups = groups
  }

  public func groups(on side: DeckSide, space: String? = nil) -> [TabGroupEntry] {
    TabGroupLayout.scoped(groups, to: tabs(on: side, space: space).map(\.id))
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

  public func arranged(by order: [String]) -> DeckSnapshot {
    let place = Dictionary(order.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
    var arranged = self
    arranged.tabs = tabs.enumerated()
      .sorted { (place[$0.element.id] ?? order.count, $0.offset) < (place[$1.element.id] ?? order.count, $1.offset) }
      .map(\.element)
    return arranged
  }

  public var privateCount: Int { tabs.count(where: \.isPrivate) }

  public func spaceScope(core: [CoreTab]) -> SpaceScope {
    guard spaces.count > 1, let current = currentSpace?.id else { return .unsplit }
    let known = spaces.map(\.id)
    let byID = Dictionary(core.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let plain = SpaceScope(current: current, defaultId: defaultSpaceId ?? spaces.first?.id, known: known)
    var assigned: [String: String] = [:]
    for tab in tabs where !tab.isPrivate {
      guard let space = tab.spaceId, let coreTab = byID[tab.id], plain.space(of: coreTab) != space else { continue }
      assigned[tab.id] = space
    }
    return SpaceScope(current: current, defaultId: plain.defaultId, known: known, assigned: assigned)
  }
}
