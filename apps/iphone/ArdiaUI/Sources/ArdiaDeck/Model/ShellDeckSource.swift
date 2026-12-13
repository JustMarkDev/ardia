import ArdiaShell
import Foundation
import Observation

@Observable
public final class ShellDeckSource: DeckSource {
  struct ClosedTab: Hashable {
    let tab: CoreTab
    let spaceId: String?
    let title: String
  }

  @ObservationIgnored private let model: AppModel
  @ObservationIgnored private let wallClockMs: () -> Int64
  private var order: [String] = []
  private var spaceOf: [String: String] = [:]
  private var titles: [String: String] = [:]
  private var pinned: Set<String> = []
  private var received: [String: String] = [:]
  private var closedGroups: [[ClosedTab]] = []
  private var reopenedAs: [String: String] = [:]
  public private(set) var spaces: [DeckSpace]
  public private(set) var currentSpaceId: String?
  public var syncOn: Bool
  public var devices: [String]

  public init(
    model: AppModel,
    spaces: [DeckSpace] = [],
    syncOn: Bool = false,
    devices: [String] = [],
    wallClockMs: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) }
  ) {
    self.model = model
    self.spaces = spaces
    self.syncOn = syncOn
    self.devices = devices
    self.wallClockMs = wallClockMs
    currentSpaceId = spaces.first?.id
  }

  public var snapshot: DeckSnapshot {
    let core = model.tabs
    let live = core.tabs.map(\.id)
    let ordered = DeckOrder.merge(shown: order, live: live)
    let byID = Dictionary(core.tabs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let tabs = ordered.compactMap { id in byID[id].map(deckTab) }
    return DeckSnapshot(
      tabs: tabs,
      selectedId: core.selectedId,
      spaces: spaces,
      currentSpaceId: currentSpaceId,
      canReopen: !closedGroups.isEmpty,
      syncOn: syncOn,
      devices: devices
    )
  }

  public func lastClosedCount() -> Int { closedGroups.last?.count ?? 0 }

  public func currentID(for id: String) -> String {
    var current = id
    var hops = 0
    while let next = reopenedAs[current], hops < 64 {
      current = next
      hops += 1
    }
    return current
  }

  public func assign(_ tabID: String, to spaceId: String) {
    spaceOf[tabID] = spaceId
  }

  public func markReceived(_ tabID: String, from device: String) {
    received[tabID] = device
  }

  public func setTitle(_ tabID: String, _ title: String) {
    titles[tabID] = title
  }

  public func setPinned(_ tabID: String, _ isPinned: Bool) {
    if isPinned { pinned.insert(tabID) } else { pinned.remove(tabID) }
  }

  public func replaceSpaces(_ spaces: [DeckSpace], current: String?) {
    self.spaces = spaces
    currentSpaceId = current ?? spaces.first?.id
  }

  private func deckTab(_ tab: CoreTab) -> DeckTab {
    let display = model.core.displayUrl(tab.url)
    return DeckTab(
      id: tab.id,
      url: tab.url,
      title: tab.title.isEmpty ? titles[tab.id] ?? "" : tab.title,
      host: display.hostUnicode.isEmpty ? display.host : display.hostUnicode,
      isPrivate: tab.isPrivate,
      spaceId: tab.isPrivate ? nil : spaceOf[tab.id] ?? tab.spaceId ?? spaces.first?.id,
      receivedFrom: received[tab.id],
      isPinned: pinned.contains(tab.id)
    )
  }

  @discardableResult
  public func perform(_ action: DeckAction) -> Bool {
    switch action {
    case .select(let id):
      guard model.tabs.tabs.contains(where: { $0.id == id }) else { return false }
      model.selectTab(id: id)
      return true
    case .close(let ids):
      return close(ids: ids)
    case .closeAll:
      let side = snapshot.tabs(on: .normal).map(\.id)
      let privates = model.tabs.tabs.filter(\.isPrivate).map(\.id)
      return close(ids: privates + side)
    case .closeAllPrivate:
      return close(ids: model.tabs.tabs.filter(\.isPrivate).map(\.id))
    case .reopenLastClosed:
      return reopen()
    case .moveToSpace(let id, let spaceId):
      guard spaces.contains(where: { $0.id == spaceId }), model.tabs.tabs.contains(where: { $0.id == id && !$0.isPrivate }) else { return false }
      spaceOf[id] = spaceId
      return true
    case .move(let id, let before):
      let current = snapshot.tabs.map(\.id)
      guard current.contains(id) else { return false }
      order = DeckOrder.moving(id, before: before, in: current)
      return true
    case .selectSpace(let id):
      guard spaces.contains(where: { $0.id == id }), currentSpaceId != id else { return false }
      currentSpaceId = id
      return true
    case .setPinned(let id, let isPinned):
      guard model.tabs.tabs.contains(where: { $0.id == id && !$0.isPrivate }), pinned.contains(id) != isPinned else { return false }
      setPinned(id, isPinned)
      return true
    }
  }

  private func close(ids: [String]) -> Bool {
    let byID = Dictionary(model.tabs.tabs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let closing = ids.compactMap { byID[$0] }
    guard !closing.isEmpty else { return false }
    order = DeckOrder.merge(shown: order, live: model.tabs.tabs.map(\.id))
    let keep = closing.filter { !$0.isPrivate }.map { tab in
      ClosedTab(tab: tab, spaceId: spaceOf[tab.id] ?? tab.spaceId, title: tab.title.isEmpty ? titles[tab.id] ?? "" : tab.title)
    }
    var changed = false
    for tab in closing {
      do {
        try model.core.apply(.close(id: tab.id), nowMs: wallClockMs())
        changed = true
      } catch {
        continue
      }
    }
    if !keep.isEmpty { closedGroups.append(keep) }
    if changed { model.refreshTabs() }
    return changed
  }

  private func reopen() -> Bool {
    guard let group = closedGroups.popLast() else { return false }
    let selected = model.tabs.selectedId
    var reopened = 0
    for closed in group {
      do {
        let snapshot = try model.core.apply(.open(url: closed.tab.url, isPrivate: false, fromAnotherApp: false), nowMs: wallClockMs())
        guard let newID = snapshot.selectedId else { continue }
        if let at = order.firstIndex(of: closed.tab.id) { order[at] = newID }
        if let space = closed.spaceId { spaceOf[newID] = space }
        if !closed.title.isEmpty { titles[newID] = closed.title }
        reopenedAs[closed.tab.id] = newID
        reopened += 1
      } catch {
        continue
      }
    }
    _ = try? model.core.apply(.select(id: selected), nowMs: wallClockMs())
    model.refreshTabs()
    return reopened > 0
  }
}
