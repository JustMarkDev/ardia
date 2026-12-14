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
        surface(core: core, geometry: geometry, safeTop: proxy.safeAreaInsets.top)
          .frame(width: screen.width, height: screen.height)
          .ignoresSafeArea()
      } else {
        Color(uiColor: .systemBackground).ignoresSafeArea()
      }
    }
    .ignoresSafeArea(.keyboard)
    .onAppear {
      session.attach(model)
    }
    .onChange(of: model.tabs, initial: true) { _, tabs in
      session.sync(with: tabs)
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
    .onDisappear { session.parkLive() }
    .onChange(of: model.shell.surface) { _, surface in
      if surface != .browsing { frozenOrder = nil }
    }
    .onChange(of: miniPlayerTab != nil, initial: true) { _, showing in
      if model.isMiniPlayerShowing != showing { model.isMiniPlayerShowing = showing }
    }
    .task { await runLaunchScript() }
  }

  @ViewBuilder
  private func surface(core: CoreTab, geometry: BarGeometry, safeTop: CGFloat) -> some View {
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
    let bottomInset = presentation == .hidden ? 0 : geometry.pageBottomSlot
    let tabs = drag.tabs(for: model.tabs)
    let line = tabs.line(isPrivate: core.isPrivate, frozen: frozenOrder)
    let index = line.firstIndex { $0.id == core.id } ?? 0
    let shown = shownTab(line: line, index: index) ?? tab
    ZStack {
      StageBackdrop(transition: deckTransition, canvas: Color(rgb: SpaceInk.windowTintStops(for: model.spaceLook, dark: page.isPrivate || appScheme == .dark).0))
      pageStack(tab: tab, line: line, index: index, geometry: geometry, safeTop: safeTop, bottomInset: bottomInset)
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
        recentTabs: tabs.recentTabs(excluding: core.id),
        tint: nil,
        lineColor: SpaceInk.loadingLine(for: model.spaceLook, dark: barScheme(shown.state) == .dark, incognito: page.isPrivate),
        hiddenAnchor: model.shell.search?.anchor,
        downloads: session.downloads,
        actions: actions(tab: tab, core: core, line: line, index: index, geometry: geometry),
        pillWidth: $pillWidth
      )
      .environment(\.colorScheme, barScheme(shown.state))
      .background {
        Color.clear
          .contentShape(.rect)
          .frame(width: geometry.screen.width, height: geometry.control + BarDrag.bandPadding * 2)
          .position(x: geometry.screen.width / 2, y: geometry.row.midY)
          .allowsHitTesting(presentation == .expanded)
      }
      .modifier(PullFade(transition: deckTransition))
      .gesture(BarPanGesture(
        intent: { translation in
          BarGestureRules.intent(translation: translation, pullEnabled: model.shell.search == nil, pagerEnabled: presentation == .expanded)
        },
        onEvent: { event in barEvent(event, core: core, line: line, index: index, geometry: geometry) }
      ))
      miniPlayer(geometry: geometry, presentation: presentation, barPage: shown.state)
        .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: miniPlayerState(presentation: presentation))
      if let offer = page.saveOffer {
        PasswordSaveBanner(offer: offer) { choice in
          withAnimation(reduceMotion ? Motion.fade : Motion.depart.animation) { tab.answerSave(offer, save: choice ?? false) }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.top, safeTop + 8)
        .transition(.opacity.combined(with: .offset(y: -18)))
      }
      if let summary = page.summary {
        SummaryStage(
          phase: summary, title: page.title, host: page.barHost, isPrivate: page.isPrivate,
          share: { text in TextShare.present(text) },
          close: { withAnimation(.smooth(duration: 0.45)) { tab.closeSummary() } }
        )
        .transition(.opacity.combined(with: .scale(scale: 0.96)))
        .zIndex(5)
      }
      PagerCatcher(pager: pager) { event in barEvent(event, core: core, line: line, index: index, geometry: geometry) }
        .zIndex(6)
    }
    .animation(.easeOut(duration: 0.22), value: page.saveOffer)
    .animation(.smooth(duration: 0.5), value: page.summary == nil)
    .overlay(alignment: .bottom) {
      if let offer = page.loginOffer {
        PasswordFillPill(offer: offer, fill: { tab.fill($0) }, dismiss: { tab.dismissLoginOffer() })
          .padding(.bottom, geometry.screen.height - geometry.row.minY + 10)
          .transition(.opacity)
      }
    }
    .modifier(PageRequestPresenter(page: page))
    .userActivity(NSUserActivityTypeBrowsingWeb, isActive: HandoffRules.webpage(page.shareableURL, isPrivate: page.isPrivate) != nil) { activity in
      activity.webpageURL = HandoffRules.webpage(page.shareableURL, isPrivate: page.isPrivate)
      activity.title = page.title
      activity.targetContentIdentifier = core.id
      activity.isEligibleForHandoff = true
      activity.isEligibleForSearch = false
      activity.isEligibleForPrediction = false
      activity.isEligibleForPublicIndexing = false
    }
    .onChange(of: page.scrollDirection) { _, direction in
      if direction == .down { pillTapped = false }
    }
    .onChange(of: core.id) {
      pillTapped = false
      if drag.committedID != core.id {
        pager.reset()
        frozenOrder = nil
      }
      drag.committedID = nil
      session.show(core)
    }
    .onChange(of: PagerSpan(stride: PagerPhysics.stride(width: geometry.screen.width), before: index, after: line.count - 1 - index), initial: true) { _, span in
      pager.configure(stride: span.stride, before: span.before, after: span.after)
    }
    .task {
      await Task.yield()
      if session.liveTabID != model.selectedTab?.id, let selected = model.selectedTab { session.show(selected) }
    }
    .onChange(of: presentation, initial: true) { _, presentation in
      model.toastAnchor = presentation == .hidden ? .none : .barTop(fromBottom: presentation == .folded
        ? geometry.screen.height - geometry.pill(width: 0).minY
        : geometry.toastAnchorBottom)
    }
  }

  private func pageStack(tab: WebTab, line: [CoreTab], index: Int, geometry: BarGeometry, safeTop: CGFloat, bottomInset: CGFloat) -> some View {
    PageStrip(pager: pager, line: line, index: index, corner: geometry.insets.displayCorner?.radius ?? 0) { core, isCurrent in
      let slotTab = isCurrent ? tab : session.existingTab(core.id)
      ZStack {
        PageSlot(core: core, tab: slotTab, isCurrent: isCurrent, snapshots: session.snapshots, topInset: safeTop, bottomInset: bottomInset)
        if #unavailable(iOS 26), let slotTab {
          PageStatusBand(page: slotTab.state, height: safeTop)
        }
        if isCurrent, let failure = tab.state.failure {
          PageFailureView(failure: failure, isRetrying: tab.state.isRetrying, retry: { tab.reload() }, visitAnyway: { tab.visitDespiteCertificate() })
            .padding(.bottom, bottomInset)
            .background(Color(uiColor: .systemBackground))
        }
      }
    }
    .modifier(DeckPose(transition: deckTransition, screen: geometry.screen, corner: geometry.insets.displayCorner?.radius ?? 0))
    .allowsHitTesting(model.shell.sheet == nil)
    .accessibilityHidden(model.shell.sheet != nil)
  }

  @ViewBuilder
  private func miniPlayer(geometry: BarGeometry, presentation: BarPresentation, barPage: PageState) -> some View {
    if let playing = miniPlayerTab, let media = playing.state.media, presentation != .hidden {
      let scheme = playing.isPrivate ? .dark : barScheme(barPage)
      let fold = presentation == .folded ? 1.0 : 0.0
      let goTo = { if playing.id != model.selectedTab?.id { model.selectTab(id: playing.id) } else { playing.expandBar() } }
      MiniPlayer(tab: playing, media: media, geometry: geometry, fold: fold, goToTab: goTo)
        .environment(\.colorScheme, scheme)
        .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: fold)
        .transition(reduceMotion ? .opacity : .asymmetric(insertion: .offset(y: 20).combined(with: .opacity), removal: .opacity))
      if presentation == .folded {
        let beside = geometry.beside(pillWidth: pillWidth)
        MiniPlayerBeside(tab: playing, media: media)
          .environment(\.colorScheme, scheme)
          .position(x: beside.midX, y: beside.midY)
          .transition(.opacity)
      }
    }
  }

  private var miniPlayerTab: WebTab? {
    guard mediaPreferences.miniPlayer else { return nil }
    let viewingPrivate = model.selectedTab?.isPrivate ?? false
    guard let playing = session.mediaTab(isPrivate: viewingPrivate), playing.state.media != nil else { return nil }
    let shows = MiniPlayerRules.shows(
      mediaTabID: playing.id,
      mediaIsPrivate: playing.isPrivate,
      selectedID: model.selectedTab?.id,
      viewingPrivate: viewingPrivate,
      covered: model.shell.search != nil || model.shell.sheet != nil
    )
    return shows ? playing : nil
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

  private func barEvent(_ event: BarPanEvent, core: CoreTab, line: [CoreTab], index: Int, geometry: BarGeometry) {
    switch event {
    case .touched:
      pager.hold()
      model.haptics.begin(&drag.threshold)
    case .began(let kind):
      drag.kind = kind
      switch kind {
      case .pager: pager.begin()
      case .deckPull: beginPull(core: core, geometry: geometry)
      case .none: break
      }
    case .changed(let translation, _):
      switch drag.kind {
      case .pager:
        pager.drag(translation.width)
        model.haptics.track(&drag.threshold, armed: pager.isArmed)
      case .deckPull:
        let travel = max(-translation.height, 0)
        deckTransition?.updatePull(travel: travel, velocity: 0)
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
        let travel = max(-translation.height, 0)
        let outcome = deckTransition?.endPull(travel: travel, velocity: velocity.height)
          ?? (DeckPullDecision.lands(travel: travel, velocityY: velocity.height, wasArmed: drag.threshold.isArmed) ? .deck : .page)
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
      if pager.isHeld { settlePager(velocity: 0, line: line, index: index) }
    }
  }

  private func beginPull(core: CoreTab, geometry: BarGeometry) {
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
      editAddress: {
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
      previousTab: { if let previous = neighbour(line: line, index: index, step: -1) { model.selectTab(id: previous.id) } },
      nextTab: { if let next = neighbour(line: line, index: index, step: 1) { model.selectTab(id: next.id) } }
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
    let radius = moves ? pose?.corner(at: progress) ?? 0 : 0
    content
      .clipShape(.rect(cornerRadius: radius, style: .continuous))
      .scaleEffect(moves ? frame.width / screen.width : 1, anchor: .topLeading)
      .offset(x: frame.minX, y: frame.minY)
      .opacity(pose != nil && reduceMotion ? Double(1 - min(max(progress, 0), 1)) : 1)
  }
}

private struct PullFade: ViewModifier {
  let transition: (any DeckTransition)?

  func body(content: Content) -> some View {
    let progress = transition?.phase == .idle ? 0 : transition?.progress ?? 0
    content.opacity(Double(1 - min(max(progress / 0.35, 0), 1)))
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

  func tabs(for snapshot: CoreTabsSnapshot) -> BarTabs {
    if snapshot != self.snapshot {
      self.snapshot = snapshot
      cached = BarTabs(snapshot)
    }
    return cached
  }
}
#endif
