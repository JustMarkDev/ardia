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
      return !close(ids: ids).isEmpty
    case .closeAll:
      let side = snapshot.tabs(on: .normal).map(\.id)
      let privates = model.tabs.tabs.filter(\.isPrivate).map(\.id)
      return !close(ids: privates + side).isEmpty
    case .closeAllPrivate:
      return !close(ids: model.tabs.tabs.filter(\.isPrivate).map(\.id)).isEmpty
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

  private func close(ids: [String]) -> [String] {
    let byID = Dictionary(model.tabs.tabs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let closing = ids.compactMap { byID[$0] }
    guard !closing.isEmpty else { return [] }
    order = DeckOrder.merge(shown: order, live: model.tabs.tabs.map(\.id))
    let closed = closing.filter { (try? model.core.apply(.close(id: $0.id), nowMs: wallClockMs())) != nil }
    let keep = closed.filter { !$0.isPrivate }.map { tab in
      ClosedTab(tab: tab, spaceId: spaceOf[tab.id] ?? tab.spaceId, title: tab.title.isEmpty ? titles[tab.id] ?? "" : tab.title)
    }
    if !keep.isEmpty { closedGroups.append(keep) }
    if !closed.isEmpty { model.refreshTabs() }
    return closed.map(\.id)
  }

  private func reopen() -> Bool {
    guard let group = closedGroups.popLast() else { return false }
    let selected = model.tabs.selectedId
    var reopened = 0
    for closed in group where restore(closed) { reopened += 1 }
    _ = try? model.core.apply(.select(id: selected), nowMs: wallClockMs())
    model.refreshTabs()
    return reopened > 0
  }

  private func restore(_ closed: ClosedTab) -> Bool {
    do {
      let snapshot = try model.core.apply(.open(url: closed.tab.url, isPrivate: false, fromAnotherApp: false), nowMs: wallClockMs())
      guard let newID = snapshot.selectedId else { return false }
      if let at = order.firstIndex(of: closed.tab.id) { order[at] = newID }
      if let space = closed.spaceId { spaceOf[newID] = space }
      if !closed.title.isEmpty { titles[newID] = closed.title }
      reopenedAs[closed.tab.id] = newID
      return true
    } catch {
      return false
    }
  }

  public func recentlyClosed(limit: Int) -> [DeckTab] {
    let live = Set(model.tabs.tabs.map(\.id))
    var seen: Set<String> = []
    var closed: [DeckTab] = []
    for entry in closedGroups.reversed().joined() where closed.count < limit {
      guard !live.contains(entry.tab.id), seen.insert(entry.tab.id).inserted else { continue }
      let display = model.core.displayUrl(entry.tab.url)
      closed.append(DeckTab(
        id: entry.tab.id,
        url: entry.tab.url,
        title: entry.title,
        host: display.hostUnicode.isEmpty ? display.host : display.hostUnicode,
        isPrivate: false,
        spaceId: entry.spaceId
      ))
    }
    return closed
  }

  @discardableResult
  public func reopenClosed(ids: [String], selecting: String?) -> Bool {
    var reopened = 0
    for id in ids {
      guard let group = closedGroups.lastIndex(where: { $0.contains { $0.tab.id == id } }),
        let at = closedGroups[group].firstIndex(where: { $0.tab.id == id }),
        restore(closedGroups[group][at])
      else { continue }
      closedGroups[group].remove(at: at)
      if closedGroups[group].isEmpty { closedGroups.remove(at: group) }
      reopened += 1
    }
    guard reopened > 0 else { return false }
    if let selecting { _ = try? model.core.apply(.select(id: currentID(for: selecting)), nowMs: wallClockMs()) }
    model.refreshTabs()
    return true
  }

  public func duplicateTabIDs() -> [String] {
    let candidates = model.tabs.tabs.filter { !$0.isPrivate }.map {
      DeckDuplicates.Candidate(id: $0.id, url: $0.url, lastActiveMs: $0.lastActiveMs, held: pinned.contains($0.id))
    }
    return DeckDuplicates.ids(in: candidates, selected: model.tabs.selectedId)
  }

  public func closeDuplicates() -> [String] {
    close(ids: duplicateTabIDs())
  }
}
