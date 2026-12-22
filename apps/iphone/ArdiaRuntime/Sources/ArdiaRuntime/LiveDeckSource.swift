import ArdiaCoreKit
import ArdiaDeck
import ArdiaDesign
import ArdiaShell
import Foundation
import Observation

@Observable
public final class LiveDeckSource: DeckSource {
  private typealias Cache = (key: SnapshotKey, order: [MobileTab], snapshot: DeckSnapshot)

  @ObservationIgnored private let runtime: CoreRuntime
  @ObservationIgnored private weak var model: AppModel?
  @ObservationIgnored private let tabsInUse: () -> Set<String>
  @ObservationIgnored private let wallClockMs: () -> Int64
  @ObservationIgnored private var cached: Cache?
  @ObservationIgnored private var hosts: [String: String] = [:]
  @ObservationIgnored private(set) var fullReads = 0
  public private(set) var currentSpaceId: String?
  public var syncOn = false
  public var devices: [String] = []
  public var spaceLooks: [String: SpaceLook] = [:]

  public init(
    runtime: CoreRuntime, model: AppModel, tabsInUse: @escaping () -> Set<String>, wallClockMs: @escaping () -> Int64 = { Date().unixMilliseconds }
  ) {
    self.runtime = runtime
    self.model = model
    self.tabsInUse = tabsInUse
    self.wallClockMs = wallClockMs
  }

  nonisolated static func look(for color: String?) -> SpaceLook {
    guard let color else { return .defaultLook }
    if let preset = SpacePreset(rawValue: color) { return SpaceLook(preset: preset) }
    if let rgb = RGB(hexString: color) { return SpaceLook(custom: rgb) }
    return .defaultLook
  }

  nonisolated static func parsedIcon(_ raw: String?) -> (symbol: String?, emoji: String?) {
    guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else { return (nil, nil) }
    if trimmed.hasPrefix("symbol:") {
      let name = String(trimmed.dropFirst("symbol:".count).prefix(64))
      return (name.isEmpty ? nil : name, nil)
    }
    if trimmed.hasPrefix("ardia-icon:") {
      return (nil, nil)
    }
    let clipped = String(trimmed.prefix(64))
    let isSymbol = clipped.unicodeScalars.allSatisfy { $0.isASCII }
    return (isSymbol ? clipped : nil, isSymbol ? nil : clipped)
  }

  nonisolated static func space(_ space: MobileSpace, lookOverride: SpaceLook? = nil) -> DeckSpace {
    let icon = parsedIcon(space.icon)
    return DeckSpace(id: space.id, name: space.name, symbol: icon.symbol, emoji: icon.emoji, look: lookOverride ?? look(for: space.color))
  }

  struct SnapshotKey: Equatable {
    var revision: UInt64
    var spacesRevision: UInt64
    var groupsRevision: UInt64
    var currentSpaceId: String?
    var syncOn: Bool
    var devices: [String]
    var spaceLooks: [String: SpaceLook]

    func atRevision(_ revision: UInt64) -> Self {
      var key = self
      key.revision = revision
      return key
    }
  }

  nonisolated static func host(of url: String) -> String {
    let display = mobileDisplay(url)
    return display.hostUnicode.isEmpty ? display.host : display.hostUnicode
  }

  nonisolated static func tab(_ tab: MobileTab, host: String) -> DeckTab {
    DeckTab(
      id: tab.id,
      url: tab.url,
      title: tab.title,
      host: host,
      isPrivate: tab.isPrivate,
      spaceId: tab.isPrivate ? nil : tab.spaceId,
      receivedFrom: tab.receivedFromDevice,
      isPinned: tab.pinnedKey != nil
    )
  }

  public var snapshot: DeckSnapshot {
    guard let client = runtime.client else { return DeckSnapshot(syncOn: syncOn, devices: devices) }
    let key = SnapshotKey(
      revision: client.tabs.revision(),
      spacesRevision: client.tabs.spacesRevision(),
      groupsRevision: client.core.tabGroups().revision(),
      currentSpaceId: currentSpaceId,
      syncOn: syncOn,
      devices: devices,
      spaceLooks: spaceLooks
    )
    if let cached, cached.key.atRevision(key.revision) == key {
      let revision = cached.key.revision
      if revision == key.revision { return cached.snapshot }
      if let changes = runtime.tabsChanges(after: revision, through: key.revision),
        let patched = Self.patch(order: cached.order, snapshot: cached.snapshot, revision: revision, changes: changes, host: cachedHost)
      {
        if hosts.count > 2 * patched.order.count + 32 { rebuildHosts(patched.order) }
        self.cached = (key, patched.order, patched.snapshot)
        return patched.snapshot
      }
    }
    let fresh = makeSnapshot(client, key: key)
    cached = fresh
    return fresh.snapshot
  }

  nonisolated static func patch(
    order: [MobileTab], snapshot: DeckSnapshot, revision: UInt64, changes: [TabsChange], host: (String) -> String
  ) -> (order: [MobileTab], snapshot: DeckSnapshot)? {
    var order = order
    var snapshot = snapshot
    var revision = revision
    for change in changes {
      guard revision < .max, change.revision == revision + 1, change.opened == nil, change.reopenedIds.isEmpty,
        change.endedPageIds.isEmpty, change.removedIds.isEmpty, !change.clearArchived, !change.upserted.isEmpty,
        change.selectedId == snapshot.selectedId, change.spaces == nil
      else { return nil }
      for tab in change.upserted {
        guard tab.archivedAtMs == nil, let index = order.firstIndex(where: { $0.id == tab.id }) else { return nil }
        let old = order[index]
        guard old.position == tab.position, old.lastActiveMs == tab.lastActiveMs, old.spaceId == tab.spaceId, old.isPrivate == tab.isPrivate
        else { return nil }
        var deckTab = Self.tab(tab, host: host(tab.url))
        deckTab.spaceId = snapshot.tabs[index].spaceId
        order[index] = tab
        snapshot.tabs[index] = deckTab
      }
      snapshot.canReopen = change.canReopen
      revision = change.revision
    }
    return (order, snapshot)
  }

  private func cachedHost(_ url: String) -> String {
    if let host = hosts[url] { return host }
    let host = Self.host(of: url)
    hosts[url] = host
    return host
  }

  private func rebuildHosts(_ order: [MobileTab]) {
    hosts = Dictionary(order.map { ($0.url, hosts[$0.url] ?? Self.host(of: $0.url)) }, uniquingKeysWith: { first, _ in first })
  }

  private func makeSnapshot(_ client: CoreClient, key: SnapshotKey) -> Cache {
    fullReads += 1
    let deck = client.tabs.deckSnapshot()
    let mobileSpaces = client.tabs.spaces()
    let spaces = mobileSpaces.map { Self.space($0, lookOverride: spaceLooks[$0.id]) }
    let fallback = mobileSpaces.first(where: \.isCurrent)?.id ?? mobileSpaces.first(where: \.isDefault)?.id ?? spaces.first?.id
    let current = spaces.contains(where: { $0.id == currentSpaceId }) ? currentSpaceId : fallback
    let defaultId = mobileSpaces.first(where: \.isDefault)?.id ?? spaces.first?.id
    let known = Set(spaces.map(\.id))
    let order = deck.order
    rebuildHosts(order)
    let ordered = order.map { tab in
      var deckTab = Self.tab(tab, host: hosts[tab.url] ?? "")
      if !deckTab.isPrivate, deckTab.spaceId.map(known.contains) != true { deckTab.spaceId = defaultId }
      return deckTab
    }
    let snapshot = DeckSnapshot(
      tabs: ordered,
      stack: deck.stack,
      selectedId: deck.selectedId,
      spaces: spaces,
      currentSpaceId: current,
      defaultSpaceId: defaultId,
      canReopen: deck.canReopen,
      syncOn: syncOn,
      devices: devices,
      canUnpin: false,
      groups: client.core.tabGroups().list().map(Self.group)
    )
    return (key.atRevision(deck.revision), order, snapshot)
  }

  nonisolated static func group(_ group: TabGroup) -> TabGroupEntry {
    TabGroupEntry(id: group.id, name: group.name, isCollapsed: group.collapsed, isPrivate: group.isPrivate, tabIDs: group.tabIds)
  }

  public func currentID(for id: String) -> String { id }

  @discardableResult
  public func perform(_ action: DeckAction) -> Bool {
    guard let model else { return false }
    switch action {
    case .select(let id):
      guard model.tabs.tabs.contains(where: { $0.id == id }) else { return false }
      model.selectTab(id: id)
      return true
    case .closeCurrent(let id, let next):
      _ = run(.select(id: next))
      return perform(.close(ids: [id]))
    case .close(let ids):
      let live = model.tabs.tabs.filter { ids.contains($0.id) }
      let privates = live.filter(\.isPrivate).map(\.id)
      let normal = live.filter { !$0.isPrivate }.map(\.id)
      var changed = false
      if !privates.isEmpty { changed = run(.closePrivate(ids: privates)) || changed }
      if normal.count == 1, let id = normal.first {
        changed = run(.close(id: id)) || changed
      } else if !normal.isEmpty {
        changed = run(.archive(ids: normal, undoable: true)) || changed
      }
      return finish(changed)
    case .closeAll:
      let count = model.tabs.tabs.filter { !$0.isPrivate }.count
      var changed = run(.closeAllPrivate)
      if count > 0 { changed = run(.closeAll) || changed }
      return finish(changed)
    case .closeAllPrivate:
      return finish(run(.closeAllPrivate))
    case .reopenLastClosed:
      guard let change = try? runtime.applyMobile(.reopenLastClosed, nowMs: wallClockMs()) else { return false }
      followSpace(of: change.selectedId ?? change.reopenedIds.last)
      return finish(true)
    case .moveToSpace(let id, let spaceId):
      let ran = run(.moveToSpace(id: id, spaceId: spaceId))
      let moved = ran && runtime.tabsSnapshot().tabs.contains { $0.id == id && !$0.isPrivate && $0.spaceId == spaceId }
      if moved { _ = changeGroups { try $0.removeTabs(tabIds: [id]) } }
      return finish(moved)
    case .move(let id, let before):
      return finish(run(.move(id: id, before: before)))
    case .selectSpace(let id):
      guard id != currentSpaceId, snapshot.spaces.contains(where: { $0.id == id }) else { return false }
      currentSpaceId = id
      if let look = snapshot.currentSpace?.look { model.syncedLook = look }
      return true
    case .setPinned(let id, let pinned):
      guard pinned, syncOn, let tab = model.tabs.tabs.first(where: { $0.id == id }), !tab.isPrivate else { return false }
      return pin(tab)
    case .createGroup(let name, let tabIDs):
      let now = wallClockMs()
      return changeGroups { _ = try $0.create(name: name, tabIds: tabIDs, nowMs: now); return true }
    case .renameGroup(let id, let name):
      return changeGroups { try $0.rename(id: id, name: name) }
    case .setGroupCollapsed(let id, let collapsed):
      return changeGroups { try $0.setCollapsed(id: id, collapsed: collapsed) }
    case .addToGroup(let id, let tabIDs):
      return changeGroups { try $0.addTabs(id: id, tabIds: tabIDs) }
    case .removeFromGroups(let tabIDs):
      return changeGroups { try $0.removeTabs(tabIds: tabIDs) }
    case .ungroup(let id):
      return changeGroups { try $0.ungroup(id: id) }
    case .tidy(let tabIDs):
      let now = wallClockMs()
      return changeGroups { try !$0.tidy(tabIds: tabIDs, nowMs: now).groupIds.isEmpty }
    }
  }

  private func changeGroups(_ change: (TabGroups) throws -> Bool) -> Bool {
    guard let groups = runtime.client?.core.tabGroups() else { return false }
    return (try? change(groups)) ?? false
  }

  private func pin(_ tab: CoreTab) -> Bool {
    let lower = tab.url.lowercased()
    guard lower.hasPrefix("https://") || lower.hasPrefix("http://") else { return false }
    let runtime = runtime
    let url = tab.url
    let title = tab.title
    let space = currentSpaceId
    Task { [weak model] in
      let added: Bool
      if let client = await runtime.openedClient() {
        added = (try? await client.bookmarks.add(url: url, title: title, spaceId: space)) != nil
      } else {
        added = false
      }
      guard let model else { return }
      if added {
        model.refreshTabs()
      } else {
        model.toasts.show(Toast(key: "pin-failed", title: String(localized: "Couldn’t Pin to Your Mac"), tone: .warning, outcome: .error))
      }
    }
    return true
  }

  private func followSpace(of id: String?) {
    let current = snapshot
    guard let id, let tab = current.tabs.first(where: { $0.id == id }), !tab.isPrivate,
      let space = current.spaces.first(where: { $0.id == tab.spaceId }), space.id != current.currentSpaceId
    else { return }
    currentSpaceId = space.id
    model?.syncedLook = space.look
  }

  private func run(_ action: TabAction) -> Bool {
    do {
      try runtime.applyMobile(action, nowMs: wallClockMs())
      return true
    } catch {
      return false
    }
  }

  private func finish(_ changed: Bool) -> Bool {
    if changed { model?.refreshTabs() }
    return changed
  }

  public func recentlyClosed(limit: Int = 20) -> [DeckTab] {
    let closed = runtime.client?.tabs.recentlyClosed(limit: UInt32(clamping: max(0, limit))) ?? []
    return closed.filter { !$0.isPrivate }.map { Self.tab($0, host: hosts[$0.url] ?? Self.host(of: $0.url)) }
  }

  public func restoreClosed(id: String) -> Bool {
    finish(run(.restoreArchived(id: id)))
  }

  @discardableResult
  public func reopenClosed(ids: [String], selecting: String?) -> Bool {
    var changed = false
    let now = wallClockMs()
    for id in ids {
      let reopened = try? runtime.changeTabs { try $0.tabs.reopenClosedTab(id: id, nowMs: now) }
      if let reopened, !reopened.reopenedIds.isEmpty { changed = true }
    }
    guard changed else { return false }
    if let selecting { _ = run(.select(id: selecting)) }
    return finish(true)
  }

  public func duplicateTabIDs() -> [String] {
    runtime.client?.tabs.duplicateTabIds(inUse: Array(tabsInUse())) ?? []
  }

  public func closeDuplicates() -> [String] {
    let now = wallClockMs()
    let inUse = Array(tabsInUse())
    guard let change = try? runtime.changeTabs({ try $0.tabs.closeDuplicateTabs(inUse: inUse, nowMs: now) }) else { return [] }
    _ = finish(true)
    return change.endedPageIds
  }
}
