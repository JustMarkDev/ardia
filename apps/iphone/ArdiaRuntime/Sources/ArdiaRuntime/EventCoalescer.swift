import ArdiaShell
import Foundation

nonisolated public struct EventCoalescer: Hashable, Sendable {
  private var tabsRevision: UInt64?
  private var spaces = false
  private var resync = false
  private var history = false
  private var iconsUnlisted = false
  private var bookmarks = false
  private var downloads = false
  private var settings = false
  private var outboxWaiting: UInt32?
  private var ingested: UInt32 = 0
  private var refused: UInt32 = 0
  private var expired: UInt32 = 0
  private var storage: [StorageCode] = []

  public init() {}

  public var isEmpty: Bool { drained().isEmpty }

  public mutating func add(_ event: CoreEvent) {
    switch event {
    case .tabsChanged(let revision): tabsRevision = max(tabsRevision ?? 0, revision)
    case .spacesChanged: spaces = true
    case .resync: resync = true
    case .historyChanged: history = true
    case .iconsUnlisted: iconsUnlisted = true
    case .bookmarksChanged: bookmarks = true
    case .downloadsChanged: downloads = true
    case .settingsChanged: settings = true
    case .outboxWaiting(let count): outboxWaiting = count
    case .outboxIngested(let count): ingested = ingested.addingReportingOverflow(count).partialValue
    case .outboxDropped(let refused, let expired):
      self.refused = self.refused.addingReportingOverflow(refused).partialValue
      self.expired = self.expired.addingReportingOverflow(expired).partialValue
    case .storageProblem(let code): if !storage.contains(code) { storage.append(code) }
    }
  }

  public mutating func drain() -> [CoreEvent] {
    defer { self = EventCoalescer() }
    return drained()
  }

  private func drained() -> [CoreEvent] {
    var events: [CoreEvent] = []
    if resync {
      events.append(.resync)
    } else if let tabsRevision {
      events.append(.tabsChanged(revision: tabsRevision))
    }
    if spaces, !resync { events.append(.spacesChanged) }
    if history || resync { events.append(.historyChanged) }
    if iconsUnlisted && !resync { events.append(.iconsUnlisted) }
    if bookmarks || resync { events.append(.bookmarksChanged) }
    if downloads || resync { events.append(.downloadsChanged) }
    if settings || resync { events.append(.settingsChanged) }
    if let outboxWaiting { events.append(.outboxWaiting(count: outboxWaiting)) }
    if ingested > 0 { events.append(.outboxIngested(count: ingested)) }
    if refused > 0 || expired > 0 { events.append(.outboxDropped(refused: refused, expired: expired)) }
    events += storage.map { .storageProblem(code: $0) }
    return events
  }
}
