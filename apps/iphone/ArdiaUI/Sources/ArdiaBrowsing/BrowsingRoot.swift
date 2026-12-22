#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI
import UIKit
import WebKit

public struct BrowsingRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var appScheme
  @Environment(\.scenePhase) private var scenePhase
  @Environment(\.mediaPreferences) private var mediaPreferences
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @Environment(\.deckTransition) private var deckTransition

  private let session: WebSession
  @State private var liveOwner = UUID()
  @State private var pillTapped = false
  @State private var pager = BarPager()
  @State private var drag = BarDrag()
  @State private var frozenOrder: [String]?
  @State private var launched = false
  @State private var pillWidth: CGFloat = 120

  public init(session: WebSession = .shared) {
    self.session = session
  }

  public var body: some View {
    GeometryReader { proxy in
      let screen = CGSize(
        width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
        height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
      )
      let geometry = BarGeometry(
        screen: screen,
        safeLeading: proxy.safeAreaInsets.leading,
        safeTrailing: proxy.safeAreaInsets.trailing,
        safeBottom: proxy.safeAreaInsets.bottom,
        fontScale: Typography.fontScale(for: dynamicTypeSize)
      )
      if let core = model.selectedTab {
        surface(core: core, geometry: geometry, safe: proxy.safeAreaInsets)
          .frame(width: screen.width, height: screen.height)
          .ignoresSafeArea()
      } else {
        ColorRoles.canvasSurface.color.ignoresSafeArea()
      }
    }
    .ignoresSafeArea(.keyboard)
    .onChange(of: model.tabs, initial: true) { _, tabs in
      session.sync(with: tabs)
    }
    .onChange(of: deckTransition?.isArmed == true) { _, armed in
      guard drag.kind == .deckPull else { return }
      model.haptics.track(&drag.threshold, armed: armed)
    }
    .onChange(of: reduceMotion, initial: true) { _, reduced in
      pager.reduceMotion = reduced
      deckTransition?.reduceMotion = reduced
    }
    .onChange(of: scenePhase) { _, phase in
      if phase == .background { session.sceneDidEnterBackground() }
    }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
      session.didReceiveMemoryWarning()
    }
    .onDisappear { session.parkLive(owner: liveOwner) }
    .onChange(of: model.swipesByUse) { frozenOrder = nil }
    .onChange(of: model.shell.surface) { _, surface in
      if surface != .browsing {
        frozenOrder = nil
        session.closePeek()
      }
    }
    .task { await runLaunchScript() }
  }

  @ViewBuilder
  private func surface(core: CoreTab, geometry: BarGeometry, safe: EdgeInsets) -> some View {
    let safeTop = safe.top
    let tab = session.tab(for: core)
    let page = tab.state
    let presentation = BarFoldInput(
      collapseEnabled: true,
      scrollDirection: page.scrollDirection,
      pillTapped: pillTapped,
      findOpen: page.isFindPresented,
      fullscreen: page.isFullscreen,
      failed: page.failure != nil
    ).presentation
    let bottomInset: CGFloat = switch presentation {
    case .hidden: 0
    case .folded: geometry.foldedPageBottomSlot
    case .expanded: geometry.pageBottomSlot
    }
    let tabs = drag.tabs(for: model.tabs, byUse: model.swipesByUse)
    let line = tabs.line(isPrivate: core.isPrivate, frozen: frozenOrder, scope: model.spaceScope, selectedId: core.id)
    let index = line.firstIndex { $0.id == core.id } ?? 0
    let shown = shownTab(line: line, index: index) ?? tab
    ZStack {
      StageBackdrop(transition: deckTransition, canvas: Color(rgb: SpaceInk.windowTintStops(for: model.spaceLook, dark: page.isPrivate || appScheme == .dark).0))
      pageStack(tab: tab, line: line, index: index, geometry: geometry, safe: safe, bottomInset: bottomInset)
      ScrollEdgeAnchor(scrollView: tab.webView?.scrollView)
        .frame(width: geometry.row.width, height: geometry.control)
        .position(x: geometry.row.midX, y: geometry.row.midY)
        .opacity(presentation == .expanded ? 1 : 0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
      PageBar(
        geometry: geometry,
        page: shown.state,
        presentation: presentation,
        pillShift: BarGeometry.pillShift(besideShowing: miniPlayerState(presentation: presentation) == .beside),
        tabCount: line.count,
        recentTabs: tabs.recentTabs(excluding: core.id, scope: model.spaceScope),
        tint: SpaceInk.glassTint(for: model.spaceLook, incognito: page.isPrivate),
        lineColor: SpaceInk.loadingLine(for: model.spaceLook, dark: barScheme(shown.state) == .dark, incognito: page.isPrivate),
        hiddenAnchor: model.shell.search?.anchor,
        downloads: session.downloads,
        actions: actions(tab: tab, core: core, line: line, index: index, geometry: geometry),
        pillWidth: $pillWidth
      )
      .environment(\.colorScheme, barScheme(shown.state))
      .modifier(PullFade(transition: deckTransition))
      .background {
        Color.clear
          .contentShape(.rect)
          .frame(width: geometry.screen.width, height: geometry.control + BarDrag.bandPadding * 2)
          .position(x: geometry.screen.width / 2, y: geometry.row.midY)
          .allowsHitTesting(presentation == .expanded && deckTransition?.bar?.handed != true)
      }
      .gesture(BarPanGesture(
        intent: { translation in
          BarGestureRules.intent(
            translation: translation,
            pullEnabled: canStartDeckPull(page: page),
            pagerEnabled: presentation == .expanded && !isDeckAnimating
          )
        },
        onEvent: { event in barEvent(event, core: core, line: line, index: index, geometry: geometry) }
      ))
      .opacity(page.isZapping ? 0 : 1)
      .allowsHitTesting(!page.isZapping && !isDeckLanding)
      .accessibilityHidden(page.isZapping)
      .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: page.isZapping)
      miniPlayerBeside(geometry: geometry, presentation: presentation, barPage: shown.state)
        .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: miniPlayerState(presentation: presentation))
      SaveOfferLayer(tab: tab, safeTop: safeTop)
      SummaryLayer(tab: tab, safeTop: safeTop)
        .zIndex(5)
      ElementZapLayer(tab: tab, geometry: geometry)
        .zIndex(5)
      PagerCatcher(pager: pager) { event in barEvent(event, core: core, line: line, index: index, geometry: geometry) }
        .zIndex(6)
      if let peek = session.peek, peek.sourceID == core.id {
        peekStage(peek, geometry: geometry, safe: safe, bottomInset: bottomInset)
          .zIndex(7)
      }
    }
    .modifier(LoginOfferPill(tab: tab, bottomPadding: geometry.screen.height - geometry.row.minY + 10))
    .modifier(PageRequestPresenter(page: page))
    .modifier(PageHandoff(page: page, tabID: core.id))
    .onChange(of: page.scrollDirection) { _, direction in
      if direction == .down { pillTapped = false }
    }
    .onChange(of: core.id, initial: true) { previous, current in
      session.attach(model)
      if previous != current {
        session.existingTab(previous)?.finishElementZap()
        pillTapped = false
        if drag.committedID != current {
          pager.reset()
          frozenOrder = nil
        }
        drag.committedID = nil
      }
      if !isDeckOpening { session.show(core, owner: liveOwner) }
    }
    .onChange(of: PagerSpan(stride: PagerPhysics.stride(width: geometry.screen.width), before: index, after: line.count - 1 - index), initial: true) { _, span in
      pager.configure(stride: span.stride, before: span.before, after: span.after)
    }
    .onChange(of: isDeckOpening) { _, opening in
      if !opening { showSelectedWhenSettled() }
    }
    .modifier(MiniPlayerDockReport(page: page, presentation: presentation, dark: barScheme(shown.state) == .dark))
    .onChange(of: presentation, initial: true) { _, presentation in
      model.toastAnchor = presentation == .hidden ? .none : .barTop(fromBottom: presentation == .folded
        ? geometry.screen.height - geometry.pill(width: 0).minY
        : geometry.toastAnchorBottom)
    }
  }

  private func peekStage(_ peek: PagePeek, geometry: BarGeometry, safe: EdgeInsets, bottomInset: CGFloat) -> some View {
    let region = CGRect(origin: .zero, size: geometry.screen)
    let displayCorner = geometry.insets.displayCorner?.radius
    return PeekStage(
      peek: peek,
      session: session,
      region: region,
      card: PeekMetrics.cardFrame(region: region, insets: safe, margin: PeekMetrics.margin),
      corner: PeekMetrics.corner(outer: displayCorner, margin: PeekMetrics.margin),
      tabCorner: displayCorner ?? 0,
      tabTopInset: safe.top,
      tabBottomInset: bottomInset
    )
    .id(peek.id)
  }

  private func pageStack(tab: WebTab, line: [CoreTab], index: Int, geometry: BarGeometry, safe: EdgeInsets, bottomInset: CGFloat) -> some View {
    PageStrip(pager: pager, line: line, index: index, corner: geometry.insets.displayCorner?.radius ?? 0) { core, isCurrent in
      let slotTab = isCurrent ? tab : session.existingTab(core.id)
      ZStack {
        PageSlot(core: core, tab: slotTab, isCurrent: isCurrent, snapshots: session.snapshots, topInset: safe.top, bottomInset: bottomInset, heldInsets: HeldInsets.whileMoving(deck: deckTransition?.phase, pager: pager, safe: safe))
        if let slotTab {
          if #unavailable(iOS 26) {
            PageStatusBand(page: slotTab.state, height: safe.top)
          } else if slotTab.state.isNightShadeActive {
            PageStatusBand(page: slotTab.state, height: safe.top)
          }
        }
        if isCurrent, let failure = tab.state.failure {
          PageFailureView(failure: failure, isRetrying: tab.state.isRetrying, retry: { tab.reload() }, visitAnyway: { tab.visitDespiteCertificate() })
            .padding(.bottom, bottomInset)
            .background(ColorRoles.canvasSurface.color)
        }
      }
    }
    .modifier(DeckPose(transition: deckTransition, screen: geometry.screen, corner: geometry.insets.displayCorner?.radius ?? 0))
    .allowsHitTesting(model.shell.sheet == nil)
    .accessibilityHidden(model.shell.sheet != nil)
  }

  @ViewBuilder
  private func miniPlayerBeside(geometry: BarGeometry, presentation: BarPresentation, barPage: PageState) -> some View {
    if let playing = miniPlayerTab, let media = playing.state.media, presentation == .folded {
      let beside = geometry.beside(pillWidth: pillWidth)
      MiniPlayerBeside(tab: playing, media: media)
        .environment(\.colorScheme, playing.isPrivate ? .dark : barScheme(barPage))
        .position(x: beside.midX, y: beside.midY)
        .transition(.opacity)
    }
  }

  private var miniPlayerTab: WebTab? {
    MiniPlayerSource(model: model, preferences: mediaPreferences).audio(in: session)
  }

  private func miniPlayerState(presentation: BarPresentation) -> MiniPlayerState {
    guard miniPlayerTab != nil, presentation != .hidden else { return .hidden }
    return presentation == .folded ? .beside : .card
  }

  private func barScheme(_ page: PageState) -> ColorScheme {
    if page.isPrivate { return .dark }
    switch page.barTone {
    case .dark: return .dark
    case .light: return .light
    case nil: return appScheme
    }
  }

  private func shownTab(line: [CoreTab], index: Int) -> WebTab? {
    let position = index + pager.nearest
    guard pager.nearest != 0, line.indices.contains(position) else { return nil }
    return session.tab(for: line[position])
  }

  private func neighbour(line: [CoreTab], index: Int, step: Int) -> CoreTab? {
    line.indices.contains(index + step) ? line[index + step] : nil
  }

  private var isDeckAnimating: Bool {
    guard let phase = deckTransition?.phase else { return false }
    switch phase {
    case .landingInDeck, .openingCard: return true
    case .idle, .pulling, .returningToPage: return false
    }
  }

  private var isDeckOpening: Bool {
    if case .openingCard = deckTransition?.phase { return true }
    return false
  }

  private func showSelectedWhenSettled() {
    guard !isDeckOpening, model.shell.surface == .browsing, let selected = model.selectedTab else { return }
    session.show(selected, owner: liveOwner)
  }

  private var isDeckLanding: Bool {
    if case .landingInDeck = deckTransition?.phase { return true }
    return false
  }

  private func canStartDeckPull(page: PageState) -> Bool {
    model.shell.search == nil && model.shell.sheet == nil && page.summary == nil && session.peek == nil && !isDeckLanding
  }

  private func barEvent(_ event: BarPanEvent, core: CoreTab, line: [CoreTab], index: Int, geometry: BarGeometry) {
    switch event {
    case .touched:
      guard !isDeckLanding else { return }
      if !isDeckAnimating { pager.hold() }
      model.haptics.begin(&drag.threshold)
    case .began(let kind):
      if drag.kind == .deckPull, kind != .deckPull {
        deckTransition?.cancelPull()
        model.haptics.end(&drag.threshold, committed: false)
      } else if drag.kind == .pager, kind != .pager {
        settlePager(velocity: 0, line: line, index: index)
      }
      drag.kind = kind
      switch kind {
      case .pager: pager.begin()
      case .deckPull:
        guard !isDeckLanding else {
          drag.kind = .none
          return
        }
        beginPull(core: core, geometry: geometry)
      case .none: break
      }
    case .changed(let translation, let velocity):
      switch drag.kind {
      case .pager:
        pager.drag(translation.width)
        model.haptics.track(&drag.threshold, armed: pager.isArmed)
      case .deckPull:
        guard case .pulling = deckTransition?.phase else { return }
        let travel = DeckPullDecision.travel(finger: -translation.height)
        deckTransition?.updatePull(travel: travel, velocity: 0)
        deckTransition?.updateDrift(translation.width, velocity: velocity.width)
        let armed = deckTransition?.isArmed ?? DeckPullDecision.isArmed(travel: travel, wasArmed: drag.threshold.isArmed)
        model.haptics.track(&drag.threshold, armed: armed)
      case .none:
        break
      }
    case .ended(let translation, let velocity):
      let kind = drag.kind
      drag.kind = .none
      switch kind {
      case .pager:
        settlePager(velocity: velocity.width, line: line, index: index)
      case .deckPull:
        guard case .pulling = deckTransition?.phase else {
          model.haptics.end(&drag.threshold, committed: false)
          return
        }
        let travel = DeckPullDecision.travel(finger: -translation.height)
        deckTransition?.updateDrift(translation.width, velocity: velocity.width)
        let outcome = deckTransition?.endPull(travel: travel, velocity: velocity.height)
          ?? (DeckPullDecision.lands(travel: travel, velocityY: velocity.height) ? .deck : .page)
        model.haptics.end(&drag.threshold, committed: outcome == .deck)
        if outcome == .deck { model.send(.openDeck) }
      case .none:
        break
      }
    case .cancelled:
      let kind = drag.kind
      drag.kind = .none
      switch kind {
      case .pager:
        settlePager(velocity: 0, line: line, index: index)
      case .deckPull:
        deckTransition?.cancelPull()
        model.haptics.end(&drag.threshold, committed: false)
      case .none:
        break
      }
    case .lifted:
      if drag.kind == .deckPull {
        drag.kind = .none
        deckTransition?.cancelPull()
        model.haptics.end(&drag.threshold, committed: false)
      } else if pager.isHeld {
        settlePager(velocity: 0, line: line, index: index)
      }
    }
  }

  private func beginPull(core: CoreTab, geometry: BarGeometry) {
    session.captureLiveSnapshot(for: core.id)
    deckTransition?.beginPull(
      tabID: core.id,
      pageFrame: CGRect(origin: .zero, size: geometry.screen),
      pageCorner: geometry.insets.displayCorner?.radius ?? 0
    )
  }

  private func settlePager(velocity: CGFloat, line: [CoreTab], index: Int) {
    let steps = pager.end(velocity: velocity)
    model.haptics.end(&drag.threshold, committed: steps != 0)
    guard steps != 0, let target = neighbour(line: line, index: index, step: steps) else { return }
    if line.indices.contains(index) { session.captureLiveSnapshot(for: line[index].id) }
    select(target, keeping: line)
  }

  private func step(to target: CoreTab, line: [CoreTab]) {
    pager.reset()
    select(target, keeping: line)
  }

  private func select(_ target: CoreTab, keeping line: [CoreTab]) {
    drag.committedID = target.id
    model.selectTab(id: target.id)
    guard model.selectedTab?.id == target.id else {
      drag.committedID = nil
      frozenOrder = nil
      return
    }
    frozenOrder = line.map(\.id)
  }

  private func openDeck(core: CoreTab, geometry: BarGeometry) {
    session.captureLiveSnapshot(for: core.id)
    guard let deckTransition, deckTransition.phase == .idle else {
      model.send(.openDeck)
      return
    }
    beginPull(core: core, geometry: geometry)
    deckTransition.endPull(travel: DeckPullDecision.landTravel, velocity: 0)
    model.send(.openDeck)
  }

  private func actions(tab: WebTab, core: CoreTab, line: [CoreTab], index: Int, geometry: BarGeometry) -> BarActions {
    BarActions(
      openDeck: { openDeck(core: core, geometry: geometry) },
      newTab: {
        model.isIncognito = tab.isPrivate
        model.send(.openSearch(SearchSession(anchor: .barPlus, incognito: tab.isPrivate)))
      },
      newIncognitoTab: {
        model.isIncognito = true
        model.send(.openSearch(SearchSession(anchor: .barPlus, incognito: true)))
      },
      editAddress: {
        model.isIncognito = tab.isPrivate
        model.send(.openSearch(SearchSession(anchor: .address, query: tab.state.url?.absoluteString ?? "", incognito: tab.isPrivate)))
      },
      pageMenu: { model.send(.present(.pageMenu)) },
      expand: {
        pillTapped = true
        tab.expandBar()
      },
      copyLink: {
        guard let url = tab.state.shareableURL else { return }
        LinkPasteboard.copy(url, isPrivate: tab.isPrivate)
        model.toasts.show(.copiedLink())
      },
      share: {
        guard let url = tab.state.shareableURL else { return }
        model.send(.present(.share(url: url.absoluteString)))
      },
      pasteAndGo: { pasteAndGo(into: tab) },
      reload: { tab.reload() },
      selectTab: { id in model.selectTab(id: id) },
      closeTab: { model.closeTab(id: core.id) },
      goBack: { tab.goBack() },
      goForward: { tab.goForward() },
      openDownloads: {
        session.downloads.markFailuresSeen()
        model.present(.library(.downloads), from: .downloads)
      },
      previousTab: { if let previous = neighbour(line: line, index: index, step: -1) { step(to: previous, line: line) } },
      nextTab: { if let next = neighbour(line: line, index: index, step: 1) { step(to: next, line: line) } }
    )
  }

  private func pasteAndGo(into tab: WebTab) {
    let pasteboard = UIPasteboard.general
    let text = pasteboard.url?.absoluteString ?? pasteboard.string ?? ""
    guard !text.isEmpty else { return }
    do {
      let validated = try model.core.validateExternalUrl(text, source: .pasted)
      if let url = NavigationPolicy.pageLink(validated.url) {
        tab.load(url)
      }
    } catch {
      model.send(.openSearch(SearchSession(anchor: .address, query: String(text.prefix(2048)), incognito: tab.isPrivate)))
    }
  }

  private func runLaunchScript() async {
    guard !launched else { return }
    launched = true
    let launch = BrowsingLaunch.current
    guard launch.findQuery != nil || launch.overlay != nil else { return }
    try? await Task.sleep(for: launch.delay)
    if let query = launch.findQuery { session.liveTab?.presentFind(query: query) }
    if let overlay = launch.overlay.flatMap(PageOverlayPreview.init(rawValue:)) { session.liveTab?.showOverlayPreview(overlay) }
  }
}

private struct DeckPose: ViewModifier {
  let transition: (any DeckTransition)?
  let screen: CGSize
  let corner: CGFloat
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  func body(content: Content) -> some View {
    let pose = transition?.phase == .idle ? nil : transition?.pose
    let progress = transition?.progress ?? 0
    let moves = pose != nil && !reduceMotion && screen.width > 0
    let frame = moves ? pose?.frame(at: progress) ?? CGRect(origin: .zero, size: screen) : CGRect(origin: .zero, size: screen)
    let scale = moves ? frame.width / screen.width : 1
    let radius = moves ? (pose?.corner(at: progress) ?? 0) / max(scale, 0.01) : 0
    content
      .clipShape(.rect(cornerRadius: radius, style: .continuous))
      .scaleEffect(scale, anchor: .topLeading)
      .offset(x: frame.minX, y: frame.minY)
      .opacity(pose != nil && reduceMotion ? Double(1 - min(max(progress, 0), 1)) : 1)
      .frame(width: screen.width, height: screen.height, alignment: .topLeading)
      .mask { PageUncovered(covers: moves ? transition?.covers ?? [] : []) }
  }
}

private struct PullFade: ViewModifier {
  let transition: (any DeckTransition)?

  func body(content: Content) -> some View {
    content
      .opacity(opacity)
      .allowsHitTesting(transition?.bar?.handed != true)
  }

  private var opacity: Double {
    guard let transition else { return 1 }
    if let bar = transition.bar { return bar.handed ? 0 : 1 }
    guard case .openingCard = transition.phase else { return 1 }
    return Double(1 - min(max(transition.progress / 0.35, 0), 1))
  }
}

private struct StageBackdrop: View {
  let transition: (any DeckTransition)?
  let canvas: Color

  var body: some View {
    canvas.opacity(transition == nil || transition?.phase == .idle ? 1 : 0)
  }
}

private struct PagerCatcher: View {
  let pager: BarPager
  let onEvent: (BarPanEvent) -> Void

  var body: some View {
    if pager.isMoving {
      Color.clear
        .contentShape(.rect)
        .gesture(BarPanGesture(intent: { abs($0.width) > abs($0.height) ? .pager : .none }, onEvent: onEvent))
        .accessibilityHidden(true)
    }
  }
}

nonisolated struct PagerSpan: Hashable {
  let stride: CGFloat
  let before: Int
  let after: Int
}

final class BarDrag {
  static let bandPadding: CGFloat = 8

  var kind: BarGestureKind = .none
  var threshold = HapticThreshold()
  var committedID: String?
  private var snapshot: CoreTabsSnapshot?
  private var cached = BarTabs.empty
  private var cachedByUse = false

  func tabs(for snapshot: CoreTabsSnapshot, byUse: Bool) -> BarTabs {
    if snapshot != self.snapshot || byUse != cachedByUse {
      self.snapshot = snapshot
      cachedByUse = byUse
      cached = BarTabs(snapshot, byUse: byUse)
    }
    return cached
  }
}
#endif
