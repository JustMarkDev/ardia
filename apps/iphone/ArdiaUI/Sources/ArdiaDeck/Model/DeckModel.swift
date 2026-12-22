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
  public var layout: DeckLayoutMode {
    didSet {
      guard layout != oldValue else { return }
      app.swipesByUse = layout == .stack
      startStackOrder()
      refresh()
    }
  }
  @ObservationIgnored private var stackOrder: [String] = []
  public var confirmation: DeckConfirmation?
  public var groupEditor: DeckGroupEditor?
  public private(set) var groupRevision = 0
  public private(set) var liftedID: String?
  public private(set) var flights: [DeckFlying] = []
  public private(set) var lowering: [String: SpringAnimator] = [:]
  public private(set) var settlingSpace: (id: String, scroll: SpringAnimator)?
  public let liftOffset: SpringAnimator
  public let gapClosing: SpringAnimator
  public private(set) var gapOffsets: [String: CGFloat] = [:]
  public private(set) var pressedID: String?
  public private(set) var menuID: String?
  public private(set) var menuCoveredID: String?
  public private(set) var pressing: [String: SpringAnimator] = [:]
  @ObservationIgnored private var pressHold: Task<Void, Never>?
  public private(set) var draggingID: String?
  public private(set) var isSpacePaging = false
  public private(set) var aimedSpaceIndex: Int?
  public private(set) var gridSelectionAnchor: String?
  public private(set) var leaving: DeckLeavingPage?
  @ObservationIgnored public var pageWidth: CGFloat = 402
  @ObservationIgnored public var gridContentTop: CGFloat = 0
  @ObservationIgnored public var gridScrollReady = false
  @ObservationIgnored private var savedScroll: [DeckSide: CGFloat] = [:]
  @ObservationIgnored private var spaceScroll: [String: CGFloat] = [:]
  @ObservationIgnored private var lastFocusedID: String?
  @ObservationIgnored private var leftAt: (id: String, scroll: CGFloat)?
  @ObservationIgnored private var liftBase: CGFloat = 0
  @ObservationIgnored private var liftThreshold = HapticThreshold()
  @ObservationIgnored private var spaceBase: CGFloat = 0
  @ObservationIgnored private var dragOrder: [String] = []
  @ObservationIgnored private var armedDragID: String?
  @ObservationIgnored private var dragLanded = false
  @ObservationIgnored private let now: () -> Double

  public init(source: any DeckSource, app: AppModel, layout: DeckLayoutMode = .stack, now: @escaping () -> Double = { MediaClock.now() }) {
    self.source = source
    self.app = app
    self.layout = layout
    self.now = now
    scroll = SpringAnimator(scale: 1, now: now)
    spaceShift = SpringAnimator(scale: SpringAnimator.pointScale, now: now)
    liftOffset = SpringAnimator(0, scale: SpringAnimator.pointScale, now: now)
    gapClosing = SpringAnimator(0, scale: 1, now: now)
    snapshot = source.snapshot
    startStackOrder()
    snapshot = shownSnapshot()
    app.swipesByUse = layout == .stack
    tabs = filtered()
    publishScope()
    reloadClosedAndDuplicates()
    app.refreshSpaceScope = { [weak self] in self?.refresh() }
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

  public var pageKey: DeckPageKey { DeckPageKey(side: side, spaceID: snapshot.currentSpace?.id) }

  public var isPageMoving: Bool { isSpacePaging || leaving != nil }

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
    reload(holding: true)
  }

  private func reload(holding: Bool) {
    let wasIDs = tabs.map(\.id)
    let drawn = holding && layout == .stack ? drawnRelatives() : [:]
    snapshot = shownSnapshot()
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
    if wasIDs != nextIDs, !drawn.isEmpty { hold(drawn) }
    if let liftedID, !nextIDs.contains(liftedID) {
      self.liftedID = nil
      liftOffset.set(0)
    }
    for id in lowering.keys where !nextIDs.contains(id) { lowering[id] = nil }
  }

  private func drawnRelatives() -> [String: CGFloat] {
    let shown = CGFloat(scroll.value)
    return Dictionary(tabs.enumerated().map { ($1.id, CGFloat($0) - shown + gapOffset(for: $1.id)) }, uniquingKeysWith: { first, _ in first })
  }

  private func hold(_ drawn: [String: CGFloat]) {
    let shown = CGFloat(scroll.value)
    var offsets: [String: CGFloat] = [:]
    for (index, tab) in tabs.enumerated() {
      guard let was = drawn[tab.id] else { continue }
      let offset = was - (CGFloat(index) - shown)
      if abs(offset) > 0.001 { offsets[tab.id] = offset }
    }
    gapOffsets = offsets
    gapClosing.set(offsets.isEmpty ? 0 : 1)
    if !offsets.isEmpty {
      gapClosing.animate(to: 0, velocity: 0, token: Motion.layout) { [weak self] in self?.gapOffsets = [:] }
    }
  }

  public func lift(of id: String) -> CGFloat {
    if liftedID == id { return CGFloat(liftOffset.value) }
    return lowering[id].map { CGFloat($0.value) } ?? 0
  }

  public func cardFrame(of id: String, geometry: DeckGeometry) -> CGRect? {
    guard let index = tabs.firstIndex(where: { $0.id == id }) else { return nil }
    if layout == .grid {
      let grid = DeckGridLayout(geometry: geometry)
      let contentTop = gridScrollReady ? gridContentTop : grid.restingContentTop(for: index, count: tabs.count, height: geometry.height)
      return grid.faceFrame(at: index, contentTop: contentTop, width: geometry.width)
    }
    return geometry.cardFrame(CGFloat(index) - CGFloat(scroll.value) + gapOffset(for: id), lift: lift(of: id))
  }

  public func currentCard(geometry: DeckGeometry) -> (tab: DeckTab, frame: CGRect)? {
    guard !isSearching, !isPageMoving, geometry.keyboardBottom == 0, let tab = tabs.first(where: { $0.id == snapshot.selectedId }),
      let frame = cardFrame(of: tab.id, geometry: geometry)
    else { return nil }
    return (tab, frame)
  }

  public func gapOffset(for id: String) -> CGFloat {
    (gapOffsets[id] ?? 0) * CGFloat(gapClosing.value)
  }

  public func gapOffset(at index: Int) -> CGFloat {
    tabs.indices.contains(index) ? gapOffset(for: tabs[index].id) : 0
  }

  private func closeGap(at removed: Int, wasScroll: Double, scrollVelocity: Double) {
    var offsets: [String: CGFloat] = [:]
    for (index, tab) in tabs.enumerated() {
      let offset = gapOffset(for: tab.id) + (index >= removed ? 1 : 0)
      if abs(offset) > 0.001 { offsets[tab.id] = offset }
    }
    let carried = gapVelocity(at: removed, next: offsets)
    gapOffsets = offsets
    gapClosing.set(offsets.isEmpty ? 0 : 1)
    if !offsets.isEmpty {
      gapClosing.animate(to: 0, velocity: carried, token: Motion.layout) { [weak self] in self?.gapOffsets = [:] }
    }
    let closedFocus = DeckGeometry.focusedIndex(scroll: CGFloat(wasScroll), count: tabs.count + 1) == removed
    let target = closedFocus && !tabs.isEmpty ? Double(min(removed, tabs.count - 1)) : scroll.target
    scroll.set(wasScroll)
    if abs(target - wasScroll) > 0.001 {
      scroll.animate(to: target, velocity: scrollVelocity, token: Motion.layout)
    }
  }

  private func gapVelocity(at removed: Int, next: [String: CGFloat]) -> Double {
    guard tabs.indices.contains(removed), gapClosing.isAnimating else { return 0 }
    let id = tabs[removed].id
    guard let was = gapOffsets[id], let now = next[id], abs(now) > 0.001 else { return 0 }
    return Double(was) * gapClosing.velocity / Double(now)
  }

  private func filtered() -> [DeckTab] {
    let shown = snapshot.tabs(on: side)
    let byID = Dictionary(shown.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let searching = isSearching
    return TabGroupLayout.arranged(shown.map(\.id), groups: snapshot.groups, atLastMember: layout == .stack).compactMap { slot in
      guard var tab = byID[slot.tabID] else { return nil }
      tab.groupID = slot.group?.id
      tab.groupName = slot.group?.name
      if !searching, slot.group?.isCollapsed == true { return nil }
      return tab.matches(query) ? tab : nil
    }
  }

  public var groups: [TabGroupEntry] { snapshot.groups(on: side) }

  private func shownSnapshot() -> DeckSnapshot {
    let current = source.snapshot
    guard layout == .stack, !current.stack.isEmpty else { return current }
    let known = Set(stackOrder)
    let kept = current.arranged(by: stackOrder + current.stack.filter { !known.contains($0) })
    stackOrder = TabGroupLayout.arranged(kept.tabs.map(\.id), groups: kept.groups, atLastMember: true).map(\.tabID)
    return kept.arranged(by: stackOrder)
  }

  private func startStackOrder() {
    let current = source.snapshot
    guard layout == .stack, !current.stack.isEmpty else { return }
    stackOrder = current.stack
    savedScroll = [:]
    spaceScroll = [:]
  }

  public func enter(focusing selectedID: String?) {
    startStackOrder()
    if !gapClosing.isAnimating {
      gapClosing.set(0)
      gapOffsets = [:]
    }
    lowering = lowering.filter { $0.value.isAnimating }
    if liftedID != nil, !liftOffset.isAnimating {
      liftedID = nil
      liftOffset.set(0)
    }
    if let selectedID, let group = source.snapshot.groups.first(where: { $0.isCollapsed && $0.tabIDs.contains(selectedID) }) {
      source.perform(.setGroupCollapsed(id: group.id, collapsed: false))
      groupRevision += 1
    }
    reload(holding: false)
    let ids = tabs.map(\.id)
    let position: CGFloat
    if let selectedID, let index = ids.firstIndex(of: selectedID) {
      if let tab = snapshot.tabs.first(where: { $0.id == selectedID }), tab.isPrivate != side.isIncognito {
        switchSide(to: tab.isPrivate ? .incognito : .normal, animated: false)
        enter(focusing: selectedID)
        return
      }
      position = DeckGeometry.returnScroll(index: index, leftAt: leftAt?.id == selectedID ? leftAt?.scroll : nil)
    } else if let selectedID, let tab = snapshot.tabs.first(where: { $0.id == selectedID }), tab.isPrivate != side.isIncognito {
      switchSide(to: tab.isPrivate ? .incognito : .normal, animated: false)
      enter(focusing: selectedID)
      return
    } else {
      position = DeckGeometry.initialScroll(count: ids.count)
    }
    scroll.set(Double(position))
    gridSelectionAnchor = selectedID
    gridScrollReady = false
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
    snapshot = shownSnapshot()
    tabs = filtered()
    let restored = savedScroll[target] ?? DeckGeometry.initialScroll(count: tabs.count)
    scroll.set(Double(min(max(restored, 0), CGFloat(max(tabs.count - 1, 0)))))
  }

  @discardableResult
  public func open(_ tab: DeckTab) -> Bool {
    guard source.perform(.select(id: tab.id)) else { return false }
    lastFocusedID = tab.id
    leftAt = (tab.id, CGFloat(scroll.value))
    return true
  }

  public var lifted: DeckLift? {
    liftedID.map { DeckLift(id: $0, offset: CGFloat(liftOffset.value)) }
  }

  public static let pressedScale = PressKind.filled.visual(pressed: true, reduceMotion: false).scale

  public func press(_ id: String?) {
    guard pressedID != id else { return }
    if let was = pressedID { releasePress(was) }
    pressedID = id
    pressHold?.cancel()
    pressHold = nil
    guard let id else { return }
    pressHold = Task { [weak self] in
      try? await Task.sleep(for: Motion.pressDelayWhileScrolling)
      guard !Task.isCancelled else { return }
      self?.holdPress(id)
    }
  }

  func holdPress(_ id: String) {
    guard pressedID == id else { return }
    let depth = pressing[id] ?? SpringAnimator(0, scale: 0.0003 / SpringValue.restDistance, now: now)
    pressing[id] = depth
    depth.animate(to: 1, token: Motion.press)
  }

  public func showMenu(for id: String) {
    menuID = id
    let depth = pressing[id] ?? SpringAnimator(0, scale: 0.0003 / SpringValue.restDistance, now: now)
    pressing[id] = depth
    if depth.target != 1 { depth.animate(to: 1, token: Motion.press) }
  }

  public func coverMenu(for id: String) {
    guard menuID == id else { return }
    menuCoveredID = id
  }

  public func uncoverMenu() {
    menuCoveredID = nil
  }

  public func hideMenu(for id: String) {
    guard menuID == id else { return }
    menuID = nil
    menuCoveredID = nil
    if pressedID != id { releasePress(id) }
  }

  private func releasePress(_ id: String) {
    guard menuID != id, let depth = pressing[id] else { return }
    depth.animate(to: 0, token: Motion.pressRelease) { [weak self, weak depth] in
      if let depth, self?.pressing[id] === depth { self?.pressing[id] = nil }
    }
  }

  public func pressDepth(of id: String) -> CGFloat {
    pressing[id].map { CGFloat($0.value) } ?? 0
  }

  public func pressScale(of id: String, reduceMotion: Bool) -> CGFloat {
    reduceMotion ? 1 : 1 - (1 - Self.pressedScale) * pressDepth(of: id)
  }

  public func headerCovers(at index: Int) -> [DeckHeaderCover] {
    var covers = flights.filter { $0.zIndex > Double(index) }.map { DeckHeaderCover(relative: $0.relative, lift: CGFloat($0.offset.value)) }
    if tabs.indices.contains(index + 1) {
      let next = tabs[index + 1].id
      covers.append(DeckHeaderCover(relative: CGFloat(index + 1) - CGFloat(scroll.value) + gapOffset(for: next), lift: lift(of: next)))
    }
    return covers
  }

  public func covers(over id: String, geometry: DeckGeometry) -> [DeckTransitionCover] {
    guard layout == .stack, let index = tabs.firstIndex(where: { $0.id == id }) else { return [] }
    let shown = CGFloat(scroll.value)
    return geometry.coverIndices(over: index, count: tabs.count, scroll: shown, offset: gapOffset(at:)).compactMap { later in
      let tab = tabs[later].id
      guard let frame = cardFrame(of: tab, geometry: geometry) else { return nil }
      let relative = CGFloat(later) - shown + gapOffset(for: tab)
      return DeckTransitionCover(frame: frame, corner: geometry.cardCorner * geometry.pileScale(relative))
    }
  }

  public func holdStill() {
    scroll.stop()
    if gapClosing.isAnimating {
      let held = gapOffsets.reduce(into: [String: CGFloat]()) { held, entry in
        let offset = gapOffset(for: entry.key)
        if abs(offset) > 0.001 { held[entry.key] = offset }
      }
      gapOffsets = held
      gapClosing.set(held.isEmpty ? 0 : 1)
    }
    for lowered in lowering.values { lowered.stop() }
    if liftOffset.isAnimating { liftOffset.stop() }
  }

  public func resumeMotion() {
    if !gapOffsets.isEmpty, !gapClosing.isAnimating {
      gapClosing.animate(to: 0, velocity: 0, token: Motion.layout) { [weak self] in self?.gapOffsets = [:] }
    }
    for (id, lowered) in lowering where !lowered.isAnimating {
      lowered.animate(to: 0, velocity: 0, token: Motion.snap) { [weak self, weak lowered] in
        if let lowered, self?.lowering[id] === lowered { self?.lowering[id] = nil }
      }
    }
    if let id = liftedID, !liftOffset.isAnimating, liftOffset.value != 0 {
      liftOffset.animate(to: 0, velocity: 0, token: Motion.snap) { [weak self] in
        if self?.liftedID == id { self?.liftedID = nil }
      }
    }
    let rest = DeckGeometry.focusedIndex(scroll: CGFloat(scroll.value), count: tabs.count)
    if !scroll.isAnimating, Double(rest) != scroll.value { scroll.animate(to: Double(rest), velocity: 0, token: Motion.glide) }
  }

  public func mountedCards(in range: Range<Int>) -> [DeckMountedCard] {
    range.clamped(to: tabs.indices).map { DeckMountedCard(index: $0, tab: tabs[$0]) }
  }

  public func beginLift(_ id: String) {
    press(nil)
    if let other = liftedID, other != id { lower(other) }
    let current: CGFloat
    if liftedID == id {
      current = CGFloat(liftOffset.stop())
    } else {
      current = CGFloat(lowering.removeValue(forKey: id)?.stop() ?? 0)
      liftOffset.set(Double(current))
    }
    liftedID = id
    liftBase = DeckGeometry.unlift(current)
    app.haptics.begin(&liftThreshold)
  }

  private func lower(_ id: String) {
    let velocity = liftOffset.velocity
    let value = liftOffset.stop()
    guard value != 0 else { return }
    let lowered = SpringAnimator(value, scale: SpringAnimator.pointScale, now: now)
    lowering[id] = lowered
    lowered.animate(to: 0, velocity: velocity, token: Motion.snap) { [weak self, weak lowered] in
      if let lowered, self?.lowering[id] === lowered { self?.lowering[id] = nil }
    }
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
      liftOffset.land(to: 0, velocity: Double(velocity), token: Motion.snap, reduceMotion: reduceMotion, since: SpringAnimator.releasedNow) { [weak self] in
        if self?.liftedID == id { self?.liftedID = nil }
      }
      return
    }
    liftedID = nil
    liftOffset.set(0)
    throwAway(id, from: lift, velocity: velocity, released: true, geometry: geometry, reduceMotion: reduceMotion)
  }

  public func throwAway(_ id: String, geometry: DeckGeometry, reduceMotion: Bool) {
    var lift: CGFloat = 0
    if liftedID == id {
      lift = CGFloat(liftOffset.stop())
      liftedID = nil
      liftOffset.set(0)
    } else if let lowered = lowering.removeValue(forKey: id) {
      lift = CGFloat(lowered.stop())
    }
    throwAway(id, from: lift, velocity: 0, released: false, geometry: geometry, reduceMotion: reduceMotion)
  }

  private func throwAway(_ id: String, from lift: CGFloat, velocity: CGFloat, released: Bool, geometry: DeckGeometry, reduceMotion: Bool) {
    guard !reduceMotion, let index = tabs.firstIndex(where: { $0.id == id }) else {
      withAnimation(Motion.fade) { close(id, settling: false, holding: false) }
      return
    }
    let offset = SpringAnimator(Double(lift), scale: 100, now: now)
    let relative = CGFloat(index) - CGFloat(scroll.value) + gapOffset(for: id)
    flights.append(DeckFlying(tab: tabs[index], relative: relative, isLast: index == tabs.count - 1, zIndex: Double(index) - 0.5, offset: offset))
    close(id, settling: true)
    let launch = min(velocity, DeckGeometry.throwLaunch)
    let gone = Double(geometry.flyAway)
    offset.onValue = { [weak self, weak offset] value in
      guard value <= gone else { return }
      offset?.onValue = nil
      offset?.stop()
      self?.flights.removeAll { $0.id == id }
    }
    offset.animate(to: Double(geometry.throwTarget), velocity: Double(launch), token: geometry.throwToken(from: lift, velocity: launch), since: released ? SpringAnimator.releasedNow : nil)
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
    press(nil)
    draggingID = id
    dragOrder = tabs.map(\.id)
    dragLanded = false
    app.haptics.play(.commit)
  }

  public func armDrag(_ id: String) {
    armedDragID = id
  }

  public func disarmDrag() {
    armedDragID = nil
  }

  public func beginArmedDrag() {
    guard draggingID == nil, let id = armedDragID else { return }
    beginDrag(id)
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
    guard let id = draggingID else {
      armedDragID = nil
      return
    }
    if !dragLanded, !landed, let back = DeckOrder.restore(id, in: tabs.map(\.id), original: dragOrder) {
      _ = move(back.id, before: back.before)
    }
    draggingID = nil
    armedDragID = nil
    dragOrder = []
    dragLanded = false
  }

  @discardableResult
  public func openDropped(_ urls: [URL]) -> Bool {
    guard draggingID == nil, armedDragID == nil else { return false }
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
    close(id, settling: false, holding: true)
  }

  private func close(_ id: String, settling: Bool, holding: Bool = false) {
    let removed = tabs.firstIndex { $0.id == id }
    let wasScroll = scroll.value
    let scrollVelocity = scroll.velocity
    guard source.perform(closing(id)) else { return }
    reload(holding: holding && !settling)
    if settling, let removed { closeGap(at: removed, wasScroll: wasScroll, scrollVelocity: scrollVelocity) }
  }

  private func closing(_ id: String) -> DeckAction {
    guard app.shell.surface == .deck, layout == .stack, id == snapshot.selectedId,
      let next = tabs.last(where: { $0.id != id }) ?? snapshot.tabs(on: side).last(where: { $0.id != id })
    else { return .close(ids: [id]) }
    return .closeCurrent(id: id, next: next.id)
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
    let shown = app.shell.surface == .deck && !side.isIncognito
    if app.shell.surface != .deck { app.send(.openDeck) }
    if side.isIncognito { switchSide(to: .normal, animated: false) }
    reload(holding: shown)
    let fresh = tabs.map(\.id).filter { !before.contains($0) }
    let resolved = refocus.map(source.currentID(for:))
    let target = resolved.flatMap { id in tabs.contains { $0.id == id } ? id : nil } ?? fresh.first
    if let target, let index = tabs.firstIndex(where: { $0.id == target }) {
      if shown && layout == .stack {
        scroll.animate(to: Double(index), token: Motion.layout)
      } else {
        scroll.set(Double(index))
      }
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
    let keeps = side == .normal && !isSearching
    if keeps { spaceScroll[current.id] = CGFloat(scroll.target) }
    savedScroll[.normal] = nil
    guard source.perform(.selectSpace(id: space.id)) else { return }
    if keeps, scroll.isAnimating { settle(spaceID: current.id) } else if settlingSpace?.id == space.id { settlingSpace = nil }
    app.syncedLook = space.look
    snapshot = shownSnapshot()
    tabs = filtered()
    let restored = spaceScroll[space.id] ?? DeckGeometry.initialScroll(count: tabs.count)
    scroll.set(Double(min(max(restored, 0), CGFloat(max(tabs.count - 1, 0)))))
  }

  private func settle(spaceID: String) {
    let velocity = scroll.velocity
    let target = scroll.target
    let settling = SpringAnimator(scroll.stop(), scale: 1, now: now)
    settlingSpace = (spaceID, settling)
    settling.animate(to: target, velocity: velocity, token: Motion.glide) { [weak self, weak settling] in
      if let settling, self?.settlingSpace?.scroll === settling { self?.settlingSpace = nil }
    }
  }

  public func restingOffsets(inSpaceAt index: Int) -> [String: CGFloat] {
    guard !gapOffsets.isEmpty else { return [:] }
    return tabs(inSpaceAt: index).reduce(into: [:]) { offsets, tab in
      let offset = gapOffset(for: tab.id)
      if offset != 0 { offsets[tab.id] = offset }
    }
  }

  public func restingScroll(inSpaceAt index: Int) -> CGFloat {
    let count = tabs(inSpaceAt: index).count
    if snapshot.spaces.indices.contains(index), let settling = settlingSpace, settling.id == snapshot.spaces[index].id {
      return CGFloat(settling.scroll.value)
    }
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
    leaving = nil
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
    if target != index {
      if aimed != target { app.haptics.play(.selection) }
      let shift = CGFloat(spaceShift.stop())
      selectSpace(snapshot.spaces[target])
      guard !reduceMotion else {
        spaceShift.set(0)
        isSpacePaging = false
        return
      }
      spaceShift.set(Double(shift + (target > index ? width : -width)))
    }
    spaceShift.land(to: 0, velocity: Double(velocity), token: Motion.snap, reduceMotion: reduceMotion, since: SpringAnimator.releasedNow) { [weak self] in
      self?.isSpacePaging = false
    }
  }

  public func slideToSpace(_ space: DeckSpace, reduceMotion: Bool) {
    let from = snapshot.currentSpaceIndex
    guard snapshot.currentSpace?.id != space.id, let to = snapshot.spaces.firstIndex(where: { $0.id == space.id }) else { return }
    guard !reduceMotion, side == .normal, !isSearching, !isSpacePaging else {
      selectSpace(space)
      return
    }
    let outgoing = leavingPage(placement: to > from ? -1 : 1)
    selectSpace(space)
    if pageKey != outgoing.key { slide(from: outgoing) }
  }

  public func slideSide(reduceMotion: Bool) {
    guard !reduceMotion, !isSpacePaging else {
      switchSide()
      return
    }
    let outgoing = leavingPage(placement: side.isIncognito ? -1 : 1)
    switchSide()
    if pageKey != outgoing.key { slide(from: outgoing) }
  }

  private func leavingPage(placement: CGFloat) -> DeckLeavingPage {
    let offsets = Dictionary(uniqueKeysWithValues: gapOffsets.keys.map { ($0, gapOffset(for: $0)) })
    return DeckLeavingPage(
      key: pageKey,
      tabs: tabs,
      scroll: CGFloat(scroll.value),
      offsets: offsets,
      gridContentTop: gridContentTop,
      look: snapshot.currentSpace?.look,
      hasGroups: !groups.isEmpty,
      placement: placement
    )
  }

  private func slide(from outgoing: DeckLeavingPage) {
    gapClosing.set(0)
    gapOffsets = [:]
    let velocity = leaving == nil ? 0 : spaceShift.velocity
    let shift = leaving == nil ? 0 : CGFloat(spaceShift.stop())
    leaving = outgoing
    spaceShift.set(Double(DeckPageSlide.start(shift: shift, placement: outgoing.placement, width: pageWidth)))
    spaceShift.animate(to: 0, velocity: velocity, token: Motion.handoff) { [weak self] in
      self?.leaving = nil
    }
  }

  public func cancelSpacePaging() {
    aimedSpaceIndex = nil
    spaceShift.animate(to: 0, token: Motion.layout) { [weak self] in
      self?.isSpacePaging = false
    }
  }
}

extension DeckModel {
  @discardableResult
  private func applyGroups(_ action: DeckAction) -> Bool {
    guard source.perform(action) else { return false }
    groupRevision += 1
    refresh()
    return true
  }

  private func undoTidy(_ tidied: [String: String]) {
    let still = TabGroupLayout.stillTidied(source.snapshot.groups, tidied: tidied)
    guard !still.isEmpty else { return }
    removeTabsFromGroups(still)
  }

  public func requestNewGroup(with tab: DeckTab) {
    groupEditor = .create(tabIDs: [tab.id], suggested: TabGroupCopy.suggestedName(host: tab.host))
  }

  public func requestRename(_ group: TabGroupEntry) {
    groupEditor = .rename(id: group.id, current: group.name)
  }

  public func commitGroupEditor(_ editor: DeckGroupEditor, name: String) {
    groupEditor = nil
    let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
    switch editor {
    case .create(let tabIDs, let suggested):
      createTabGroup(name: trimmed.isEmpty ? suggested : trimmed, tabIDs: tabIDs)
    case .rename(let id, _):
      guard !trimmed.isEmpty else { return }
      renameTabGroup(id: id, name: trimmed)
    }
  }

  public func toggleCollapsed(_ group: TabGroupEntry) {
    setTabGroupCollapsed(id: group.id, collapsed: !group.isCollapsed)
  }

  public func perform(_ command: DeckGroupCommand, for tab: DeckTab) {
    switch command {
    case .new: requestNewGroup(with: tab)
    case .add(let id): addTabs([tab.id], toGroup: id)
    case .remove: removeTabsFromGroups([tab.id])
    }
  }

  public func tidy() {
    tidyTabs(snapshot.tabs(on: side).map(\.id))
  }
}

extension DeckModel: TabGrouping {
  public func tabGroups(among tabIDs: [String]) -> [TabGroupEntry] {
    _ = groupRevision
    return TabGroupLayout.scoped(source.snapshot.groups, to: tabIDs)
  }

  public func createTabGroup(name: String, tabIDs: [String]) {
    guard applyGroups(.createGroup(name: name, tabIDs: tabIDs)) else {
      app.toasts.show(Toast(key: "deckGroupCreateFailed", title: TabGroupCopy.createFailed, tone: .warning, outcome: .error))
      return
    }
    app.haptics.play(.commit)
  }

  public func renameTabGroup(id: String, name: String) {
    applyGroups(.renameGroup(id: id, name: name))
  }

  public func setTabGroupCollapsed(id: String, collapsed: Bool) {
    guard applyGroups(.setGroupCollapsed(id: id, collapsed: collapsed)) else { return }
    app.haptics.play(.selection)
  }

  public func addTabs(_ tabIDs: [String], toGroup id: String) {
    guard applyGroups(.addToGroup(id: id, tabIDs: tabIDs)) else { return }
    app.haptics.play(.commit)
  }

  public func removeTabsFromGroups(_ tabIDs: [String]) {
    applyGroups(.removeFromGroups(tabIDs: tabIDs))
  }

  public func ungroupTabGroup(id: String) {
    guard applyGroups(.ungroup(id: id)) else { return }
    app.haptics.play(.commit)
  }

  public func tidyTabs(_ tabIDs: [String]) {
    let before = TabGroupLayout.scoped(source.snapshot.groups, to: tabIDs)
    let tidied = applyGroups(.tidy(tabIDs: tabIDs))
    let added = tidied ? TabGroupLayout.newlyGrouped(before: before, after: TabGroupLayout.scoped(source.snapshot.groups, to: tabIDs)) : [:]
    guard !added.isEmpty else {
      app.toasts.show(Toast(key: "deckTidy", title: TabGroupCopy.nothingToTidy, systemImage: "sparkles"))
      return
    }
    app.haptics.play(.commit)
    app.toasts.show(Toast(
      key: "deckTidy",
      title: TabGroupCopy.grouped(added.count),
      systemImage: "sparkles",
      action: Toast.Action(title: DeckCopy.undo) { [weak self] in self?.undoTidy(added) }
    ))
  }
}

extension DeckModel: TabCleanup {
  public var duplicateTabCount: Int { source.duplicateTabIDs().count }

  public func closeDuplicateTabs() {
    closeDuplicates()
  }
}
