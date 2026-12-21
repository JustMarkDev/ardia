#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct DeckRoot: View {
  @Environment(AppModel.self) private var app
  @Environment(DeckController.self) private var controller
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var driver = DeckStackDriver()
  @State private var openingTab: DeckTab?
  @State private var actions = DeckCardActions()
  @State private var containerBottom: CGFloat?

  public init() {}

  public var body: some View {
    GeometryReader { proxy in
      let screen = CGSize(
        width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
        height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
      )
      let safeSide = max(proxy.safeAreaInsets.leading, proxy.safeAreaInsets.trailing)
      let bottom = containerBottom ?? proxy.safeAreaInsets.bottom
      let geometry = DeckGeometry(
        screen: screen, safeTop: proxy.safeAreaInsets.top, safeSide: safeSide, safeBottom: bottom,
        keyboardBottom: app.shell.search == nil && proxy.safeAreaInsets.bottom > bottom ? proxy.safeAreaInsets.bottom : 0
      )
      DeckSurface(
        deck: controller.deck,
        transition: controller.transition,
        thumbnails: controller.thumbnails,
        geometry: geometry,
        driver: driver,
        openingTab: openingTab,
        actions: actions,
        onIncognito: toggleSide,
        onNewTab: newTab
      )
      .ignoresSafeArea(.container)
      .onAppear { configure(geometry) }
      .onChange(of: geometry) { _, next in configure(next) }
    }
    .background {
      Color.clear
        .onGeometryChange(for: CGFloat.self) { proxy in proxy.safeAreaInsets.bottom } action: { bottom in
          containerBottom = bottom
        }
        .ignoresSafeArea(.keyboard)
    }
    .onAppear { enter() }
    .onChange(of: controller.transition.phase) { _, phase in
      if case .openingCard = phase { return }
      openingTab = nil
    }
    .onChange(of: app.tabs.revision) { _, _ in controller.deck.refresh() }
  }

  private func enter() {
    let transition = controller.transition
    if case .landingInDeck = transition.phase {
      controller.deck.enter(focusing: transition.tabID)
    } else {
      controller.deck.enter(focusing: app.tabs.selectedId)
    }
    app.isIncognito = controller.deck.side.isIncognito
  }

  private func configure(_ geometry: DeckGeometry) {
    let transition = controller.transition
    let deck = controller.deck
    deck.pageWidth = geometry.width
    transition.screen = CGSize(width: geometry.width, height: geometry.height)
    transition.screenCorner = geometry.screenCorner
    transition.barTop = geometry.insets.barTopFromBottom
    transition.spacesInBar = { [weak deck] in deck?.snapshot.syncOn ?? false }
    transition.reduceMotion = reduceMotion
    let slot: (String) -> CGRect? = { [weak deck] id in deck?.cardFrame(of: id, geometry: geometry) }
    transition.slotFor = slot
    transition.coversFor = { [weak deck] id in deck?.covers(over: id, geometry: geometry) ?? [] }
    transition.cardFrameFor = { [weak deck] id in
      deck?.enter(focusing: id)
      return slot(id)
    }
    app.toastAnchor = .barTop(fromBottom: geometry.insets.barTopFromBottom)
    actions.open = { tab, frame in open(tab, from: frame, geometry: geometry) }
    actions.close = { tab in close(tab, geometry: geometry) }
    actions.copy = { tab in
      DeckPasteboard.copy(tab.url, isPrivate: tab.isPrivate)
      app.toasts.show(.copiedLink())
    }
    actions.pin = { [weak deck] tab in deck?.togglePin(tab) }
    actions.menu = { [weak deck] tab, phase in
      switch phase {
      case .shown: deck?.showMenu(for: tab.id)
      case .lifted: withAnimation(reduceMotion ? nil : Motion.fade) { deck?.coverMenu(for: tab.id) }
      case .ending: break
      case .ended: deck?.hideMenu(for: tab.id)
      }
    }
    actions.dragStarted = { [weak deck] in deck?.beginArmedDrag() }
    actions.dragEnded = { [weak deck] landed in
      withAnimation(Motion.snap.animation(reduceMotion: reduceMotion)) { deck?.endDrag(landed: landed) }
    }
    actions.move = { [weak deck] tab, space in
      withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck?.moveToSpace(tab, to: space) }
    }
    actions.beginDrag = { [weak deck] tab in
      if DeckGridView.tracksDragSessions {
        deck?.armDrag(tab.id)
      } else {
        deck?.beginDrag(tab.id)
      }
    }
    actions.group = { [weak deck] tab, command in
      withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck?.perform(command, for: tab) }
    }
  }

  private func open(_ tab: DeckTab, from frame: CGRect, geometry: DeckGeometry) {
    guard openingTab == nil, !actions.isMenuUp else { return }
    if case .landingInDeck = controller.transition.phase { controller.transition.hurryLanding() }
    controller.deck.holdStill()
    openingTab = tab
    let pressed = controller.deck.layout == .grid
      ? PressKind.filled.visual(pressed: true, reduceMotion: reduceMotion).scale
      : controller.deck.pressScale(of: tab.id, reduceMotion: reduceMotion)
    let corner = controller.deck.layout == .grid ? DeckGridLayout(geometry: geometry).corner : geometry.cardCorner * frame.width / geometry.cardWidth
    let deck = controller.deck
    let over = covers(over: tab, at: frame, geometry: geometry)
    guard !tab.url.isEmpty else {
      controller.transition.openCard(tabID: tab.id, cardFrame: frame, cardCorner: corner, covers: over, pressed: pressed) {
        deck.open(tab)
        openingTab = nil
      }
      return
    }
    controller.transition.openCard(tabID: tab.id, cardFrame: frame, cardCorner: corner, covers: over, pressed: pressed) {
      openingTab = nil
    }
    if !deck.open(tab) {
      controller.transition.finish()
      openingTab = nil
      deck.resumeMotion()
    }
  }

  private func covers(over tab: DeckTab, at frame: CGRect, geometry: DeckGeometry) -> [DeckTransitionCover] {
    let deck = controller.deck
    guard let resting = deck.cardFrame(of: tab.id, geometry: geometry) else { return [] }
    return deck.covers(over: tab.id, geometry: geometry).map {
      DeckTransitionCover(frame: $0.frame.offsetBy(dx: frame.minX - resting.minX, dy: 0), corner: $0.corner)
    }
  }

  private func close(_ tab: DeckTab, geometry: DeckGeometry) {
    guard controller.deck.layout == .grid else {
      controller.deck.throwAway(tab.id, geometry: geometry, reduceMotion: reduceMotion)
      return
    }
    withAnimation(Motion.snap.animation(reduceMotion: reduceMotion)) {
      controller.deck.close(tab.id)
    }
  }

  private func toggleSide() {
    withAnimation(reduceMotion ? Motion.fade : nil) { controller.deck.slideSide(reduceMotion: reduceMotion) }
    app.haptics.play(.selection)
    app.isIncognito = controller.deck.side.isIncognito
  }

  private func newTab(_ incognito: Bool) {
    app.isIncognito = incognito
    app.send(.openSearch(SearchSession(anchor: .deckPlus, incognito: incognito)))
  }
}
#endif
