import ArdiaDesign
import ArdiaShell
import CoreGraphics
import Foundation
import Observation
import SwiftUI

@Observable
public final class DeckModel {
  public let source: any DeckSource
  @ObservationIgnored public let app: AppModel
  public let scroll: SpringAnimator
  public let spaceShift: SpringAnimator
  public private(set) var snapshot: DeckSnapshot {
    didSet {
      publishScope()
      reloadClosedAndDuplicates()
    }
  }
  public private(set) var tabs: [DeckTab] = []
  public private(set) var recentlyClosed: [DeckTab] = []
  public private(set) var duplicateCount = 0
  public private(set) var side: DeckSide = .normal
  public private(set) var query = ""
  public var layout: DeckLayoutMode
  public var confirmation: DeckConfirmation?
  public private(set) var liftedID: String?
  public private(set) var flights: [DeckFlying] = []
  public let liftOffset: SpringAnimator
  public private(set) var pressedID: String?
  public private(set) var draggingID: String?
  public private(set) var isSpacePaging = false
  public private(set) var aimedSpaceIndex: Int?
  public private(set) var gridSelectionAnchor: String?
  @ObservationIgnored private var savedScroll: [DeckSide: CGFloat] = [:]
  @ObservationIgnored private var spaceScroll: [String: CGFloat] = [:]
  @ObservationIgnored private var lastFocusedID: String?
  @ObservationIgnored private var liftBase: CGFloat = 0
  @ObservationIgnored private var liftThreshold = HapticThreshold()
  @ObservationIgnored private var spaceBase: CGFloat = 0
  @ObservationIgnored private var dragOrder: [String] = []
  @ObservationIgnored private var dragLanded = false
  @ObservationIgnored private let now: () -> Double

  public init(source: any DeckSource, app: AppModel, layout: DeckLayoutMode = .stack, now: @escaping () -> Double = { MediaClock.now() }) {
    self.source = source
    self.app = app
    self.layout = layout
    self.now = now
    scroll = SpringAnimator(scale: 1, now: now)
    spaceShift = SpringAnimator(scale: 100, now: now)
    liftOffset = SpringAnimator(0, scale: 100, now: now)
    snapshot = source.snapshot
    tabs = filtered()
    publishScope()
    reloadClosedAndDuplicates()
  }

  public static let recentlyClosedLimit = 10

  public var isSearching: Bool { !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

  public var focusedIndex: Int { DeckGeometry.focusedIndex(scroll: CGFloat(scroll.value), count: tabs.count) }

  public var focusedTab: DeckTab? { tabs.indices.contains(focusedIndex) ? tabs[focusedIndex] : nil }

  public var sideTabCount: Int { snapshot.tabs(on: side).count }

  public var canPageSpaces: Bool {
    snapshot.spaces.count > 1 && side == .normal && !isSearching
  }

  public var hasIncognitoTabs: Bool { snapshot.privateCount > 0 }

  private func reloadClosedAndDuplicates() {
    let closed = source.recentlyClosed(limit: Self.recentlyClosedLimit).filter { !$0.isPrivate }
    if closed != recentlyClosed { recentlyClosed = closed }
    let duplicates = source.duplicateTabIDs().count
    if duplicates != duplicateCount { duplicateCount = duplicates }
  }

  private func publishScope() {
    let scope = snapshot.spaceScope(core: app.tabs.tabs)
    if app.spaceScope != scope { app.spaceScope = scope }
  }

  public func refresh() {
    let wasIDs = tabs.map(\.id)
    snapshot = source.snapshot
    let next = filtered()
    tabs = next
    let nextIDs = next.map(\.id)
    if wasIDs != nextIDs, !isSearching {
      let target = DeckGeometry.scrollAfterChange(was: wasIDs, next: nextIDs, scroll: CGFloat(scroll.target))
      if scroll.isAnimating {
        scroll.animate(to: Double(target), token: Motion.layout)
      } else {
        scroll.set(Double(target))
      }
    }
    if let liftedID, !nextIDs.contains(liftedID) {
      self.liftedID = nil
      liftOffset.set(0)
    }
  }

  private func settleAfterRemoval(was: [String], wasScroll: CGFloat) {
    let target = scroll.target
    guard tabs.indices.contains(Int(target)) else { return }
    let anchor = tabs[Int(target)].id
    guard let oldIndex = was.firstIndex(of: anchor) else { return }
    let start = wasScroll - CGFloat(oldIndex) + CGFloat(target)
    guard abs(start - CGFloat(target)) > 0.001 else { return }
    scroll.set(Double(start))
    scroll.animate(to: target, token: Motion.layout)
  }

  private func filtered() -> [DeckTab] {
    snapshot.tabs(on: side).filter { $0.matches(query) }
  }

  public func enter(focusing selectedID: String?) {
    refresh()
    let ids = tabs.map(\.id)
    let position: CGFloat
    if let selectedID, let index = ids.firstIndex(of: selectedID) {
      if let tab = snapshot.tabs.first(where: { $0.id == selectedID }), tab.isPrivate != side.isIncognito {
        switchSide(to: tab.isPrivate ? .incognito : .normal, animated: false)
        enter(focusing: selectedID)
        return
      }
      position = CGFloat(index)
    } else if let selectedID, let tab = snapshot.tabs.first(where: { $0.id == selectedID }), tab.isPrivate != side.isIncognito {
      switchSide(to: tab.isPrivate ? .incognito : .normal, animated: false)
      enter(focusing: selectedID)
      return
    } else {
      position = DeckGeometry.initialScroll(count: ids.count)
    }
    scroll.set(Double(position))
    gridSelectionAnchor = selectedID
  }

  public func setQuery(_ text: String) {
    guard text != query else { return }
    query = text
    tabs = filtered()
    scroll.set(Double(max(tabs.count - 1, 0)))
  }

  public func switchSide(to next: DeckSide? = nil, animated: Bool = true) {
    let target = next ?? side.toggled
    guard target != side else { return }
    savedScroll[side] = CGFloat(scroll.target)
    side = target
    query = ""
    snapshot = source.snapshot
    tabs = filtered()
    let restored = savedScroll[target] ?? DeckGeometry.initialScroll(count: tabs.count)
    scroll.set(Double(min(max(restored, 0), CGFloat(max(tabs.count - 1, 0)))))
  }

  @discardableResult
  public func open(_ tab: DeckTab) -> Bool {
    guard source.perform(.select(id: tab.id)) else { return false }
    lastFocusedID = tab.id
    return true
  }

  public var lifted: DeckLift? {
    liftedID.map { DeckLift(id: $0, offset: CGFloat(liftOffset.value)) }
  }

  public func press(_ id: String?) {
    guard pressedID != id else { return }
    pressedID = id
  }

  public func beginLift(_ id: String) {
    pressedID = nil
    let current: CGFloat = liftedID == id ? CGFloat(liftOffset.stop()) : 0
    if liftedID != id { liftOffset.set(0) }
    liftedID = id
    liftBase = DeckGeometry.unlift(current)
    app.haptics.begin(&liftThreshold)
  }

  public func updateLift(_ dy: CGFloat, velocity: CGFloat, cardHeight: CGFloat) {
    guard liftedID != nil else { return }
    let lift = DeckGeometry.lift(liftBase + dy)
    liftOffset.set(Double(lift))
    app.haptics.track(&liftThreshold, armed: DeckGeometry.shouldClose(translation: lift, velocity: velocity, cardHeight: cardHeight))
  }

  public func endLift(dy: CGFloat, velocity: CGFloat, geometry: DeckGeometry, reduceMotion: Bool) {
    guard let id = liftedID else { return }
    let lift = DeckGeometry.lift(liftBase + dy)
    let closes = DeckGeometry.shouldClose(translation: lift, velocity: velocity, cardHeight: geometry.cardHeight)
    app.haptics.end(&liftThreshold, committed: closes)
    guard closes else {
      liftOffset.animate(to: 0, velocity: Double(velocity), token: Motion.handoff) { [weak self] in
        if self?.liftedID == id { self?.liftedID = nil }
      }
      return
    }
    liftedID = nil
    liftOffset.set(0)
    guard !reduceMotion, let index = tabs.firstIndex(where: { $0.id == id }) else {
      withAnimation(Motion.fade) { close(id) }
      return
    }
    let offset = SpringAnimator(Double(lift), scale: 100, now: now)
    flights.append(DeckFlying(tab: tabs[index], relative: CGFloat(index) - CGFloat(scroll.value), offset: offset))
    close(id, settling: true)
    offset.animate(to: Double(geometry.flyAway), velocity: Double(velocity), token: Motion.handoff) { [weak self] in
      self?.flights.removeAll { $0.id == id }
    }
  }

  public func togglePin(_ tab: DeckTab) {
    let pinned = !tab.isPinned
    guard source.perform(.setPinned(id: tab.id, pinned: pinned)) else { return }
    refresh()
    app.toasts.show(Toast(
      key: "deckPin:" + tab.id,
      title: pinned ? DeckCopy.pinnedToMac : DeckCopy.unpinnedFromMac,
      systemImage: pinned ? "star.fill" : "star",
      outcome: .success
    ))
  }

  public func beginDrag(_ id: String) {
    pressedID = nil
    draggingID = id
    dragOrder = tabs.map(\.id)
    dragLanded = false
    app.haptics.play(.commit)
  }

  @discardableResult
  public func dragOver(_ target: String) -> Bool {
    guard let id = draggingID, let move = DeckOrder.move(id, over: target, in: tabs.map(\.id)) else { return false }
    guard self.move(move.id, before: move.before) else { return false }
    app.haptics.play(.selection)
    return true
  }

  public func landDrag() {
    guard draggingID != nil else { return }
    dragLanded = true
    app.haptics.play(.snap)
  }

  public func endDrag(landed: Bool) {
    guard let id = draggingID else { return }
    if !dragLanded, !landed, let back = DeckOrder.restore(id, in: tabs.map(\.id), original: dragOrder) {
      _ = move(back.id, before: back.before)
    }
    draggingID = nil
    dragOrder = []
    dragLanded = false
  }

  @discardableResult
  public func openDropped(_ urls: [URL]) -> Bool {
    guard draggingID == nil else { return false }
    let pages = urls.compactMap { url -> ValidatedUrl? in
      guard let page = try? app.core.validateExternalUrl(url.absoluteString, source: .pasted), page.kind == .web else { return nil }
      return page
    }
    guard !pages.isEmpty else { return false }
    app.haptics.play(.snap)
    for page in pages { app.openPage(page, isPrivate: side.isIncognito) }
    return true
  }

  public func close(_ id: String) {
    close(id, settling: false)
  }

  private func close(_ id: String, settling: Bool) {
    let wasIDs = tabs.map(\.id)
    let wasScroll = CGFloat(scroll.value)
    guard source.perform(.close(ids: [id])) else { return }
    refresh()
    if settling { settleAfterRemoval(was: wasIDs, wasScroll: wasScroll) }
  }

  public func requestCloseAll() {
    let normal = snapshot.tabs(on: .normal).count
    let privates = snapshot.privateCount
    guard normal + privates > 0 else {
      app.toasts.show(.noOpenTabs())
      return
    }
    confirmation = .closeAll(count: normal + privates, includesIncognito: privates > 0)
  }

  public func requestCloseIncognito() {
    guard hasIncognitoTabs else { return }
    confirmation = .closeIncognito
  }

  public func confirm(_ confirmation: DeckConfirmation) {
    self.confirmation = nil
    switch confirmation {
    case .closeAll:
      app.haptics.play(.impact)
      closeAll()
    case .closeIncognito:
      guard source.perform(.closeAllPrivate) else { return }
      app.haptics.play(.impact)
      refresh()
    }
  }

  private func closeAll() {
    guard source.perform(.closeAll) else { return }
    refresh()
  }

  public func undoClose(refocus: String?) {
    let before = Set(snapshot.tabs.map(\.id))
    guard source.perform(.reopenLastClosed) else { return }
    if app.shell.surface != .deck { app.send(.openDeck) }
    if side.isIncognito { switchSide(to: .normal, animated: false) }
    refresh()
    let fresh = tabs.map(\.id).filter { !before.contains($0) }
    let resolved = refocus.map(source.currentID(for:))
    let target = resolved.flatMap { id in tabs.contains { $0.id == id } ? id : nil } ?? fresh.first
    if let target, let index = tabs.firstIndex(where: { $0.id == target }) {
      scroll.set(Double(index))
    }
  }

  public func reopenClosed(_ tab: DeckTab) {
    guard source.reopenClosed(ids: [tab.id], selecting: nil) else { return }
    app.haptics.play(.commit)
    if side.isIncognito { switchSide(to: .normal, animated: false) }
    let target = source.currentID(for: tab.id)
    let restoredSpace = source.snapshot.tabs.first { $0.id == target }?.spaceId
    if let space = snapshot.spaces.first(where: { $0.id == restoredSpace }) { selectSpace(space) }
    refresh()
    if let index = tabs.firstIndex(where: { $0.id == target }) {
      scroll.animate(to: Double(index), token: Motion.layout)
    }
  }

  public func closeDuplicates() {
    let selected = app.tabs.selectedId
    let closed = source.closeDuplicates()
    guard !closed.isEmpty else { return }
    app.haptics.play(.impact)
    refresh()
    app.toasts.show(Toast(
      key: "deckDuplicates",
      title: TabCleanupCopy.closedDuplicates(closed.count),
      systemImage: "square.on.square",
      action: Toast.Action(title: DeckCopy.undo) { [weak self] in self?.undoCloseDuplicates(closed, selecting: selected) }
    ))
  }

  public func undoCloseDuplicates(_ ids: [String], selecting selected: String?) {
    guard source.reopenClosed(ids: ids, selecting: selected) else { return }
    if side.isIncognito { switchSide(to: .normal, animated: false) }
    refresh()
  }

  public func moveToSpace(_ tab: DeckTab, to space: DeckSpace) {
    let from = tab.spaceId ?? snapshot.currentSpace?.id
    guard let from, from != space.id, source.perform(.moveToSpace(id: tab.id, spaceId: space.id)) else { return }
    app.haptics.play(.commit)
    refresh()
    app.toasts.show(Toast(
      key: "deckMoved:" + tab.id,
      title: DeckCopy.movedToSpace(space.name),
      systemImage: "checkmark",
      action: Toast.Action(title: DeckCopy.undo) { [weak self] in self?.undoMove(tabID: tab.id, back: from) }
    ))
  }

  public func undoMove(tabID: String, back spaceId: String) {
    guard source.perform(.moveToSpace(id: tabID, spaceId: spaceId)) else { return }
    refresh()
    if let index = tabs.firstIndex(where: { $0.id == tabID }) {
      scroll.animate(to: Double(index), token: Motion.layout)
    }
  }

  public func move(_ id: String, before: String?) -> Bool {
    guard !isSearching, side == .normal, source.perform(.move(id: id, before: before)) else { return false }
    refresh()
    return true
  }

  public func selectSpace(_ space: DeckSpace) {
    guard let current = snapshot.currentSpace, space.id != current.id else { return }
    if side == .normal, !isSearching { spaceScroll[current.id] = CGFloat(scroll.target) }
    savedScroll[.normal] = nil
    guard source.perform(.selectSpace(id: space.id)) else { return }
    app.syncedLook = space.look
    snapshot = source.snapshot
    tabs = filtered()
    let restored = spaceScroll[space.id] ?? DeckGeometry.initialScroll(count: tabs.count)
    scroll.set(Double(min(max(restored, 0), CGFloat(max(tabs.count - 1, 0)))))
  }

  public func restingScroll(inSpaceAt index: Int) -> CGFloat {
    let count = tabs(inSpaceAt: index).count
    guard snapshot.spaces.indices.contains(index), let saved = spaceScroll[snapshot.spaces[index].id] else {
      return DeckGeometry.initialScroll(count: count)
    }
    return min(max(saved, 0), CGFloat(max(count - 1, 0)))
  }

  public func tabs(inSpaceAt index: Int) -> [DeckTab] {
    guard snapshot.spaces.indices.contains(index) else { return [] }
    return snapshot.tabs(on: .normal, space: snapshot.spaces[index].id)
  }

  public func beginSpacePaging() {
    guard canPageSpaces else { return }
    spaceBase = CGFloat(spaceShift.stop())
    isSpacePaging = true
    aimedSpaceIndex = snapshot.currentSpaceIndex
    app.haptics.prepare(.selection)
  }

  public func updateSpacePaging(dx: CGFloat, width: CGFloat) {
    guard isSpacePaging else { return }
    let travel = spaceBase + dx
    let index = snapshot.currentSpaceIndex
    let count = snapshot.spaces.count
    spaceShift.set(Double(SpacePaging.offset(dx: travel, index: index, count: count, width: width)))
    let aimed = SpacePaging.aimed(dx: travel, index: index, count: count, width: width)
    if aimed != aimedSpaceIndex {
      aimedSpaceIndex = aimed
      app.haptics.play(.selection)
    }
  }

  public func endSpacePaging(dx: CGFloat, velocity: CGFloat, width: CGFloat, reduceMotion: Bool) {
    guard isSpacePaging else { return }
    let travel = spaceBase + dx
    let index = snapshot.currentSpaceIndex
    let count = snapshot.spaces.count
    let target = SpacePaging.target(dx: travel, velocity: velocity, index: index, count: count, width: width)
    let aimed = aimedSpaceIndex
    aimedSpaceIndex = nil
    guard target != index else {
      spaceShift.animate(to: 0, velocity: Double(velocity), token: Motion.handoff) { [weak self] in
        self?.isSpacePaging = false
      }
      return
    }
    if aimed != target { app.haptics.play(.selection) }
    let shift = CGFloat(spaceShift.stop())
    selectSpace(snapshot.spaces[target])
    guard !reduceMotion else {
      spaceShift.set(0)
      isSpacePaging = false
      return
    }
    spaceShift.set(Double(shift + (target > index ? width : -width)))
    spaceShift.animate(to: 0, velocity: Double(velocity), token: Motion.handoff) { [weak self] in
      self?.isSpacePaging = false
    }
  }

  public func cancelSpacePaging() {
    aimedSpaceIndex = nil
    spaceShift.animate(to: 0, token: Motion.layout) { [weak self] in
      self?.isSpacePaging = false
    }
  }
}

extension DeckModel: TabCleanup {
  public var duplicateTabCount: Int { source.duplicateTabIDs().count }

  public func closeDuplicateTabs() {
    closeDuplicates()
  }
}
