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
    transition.screen = CGSize(width: geometry.width, height: geometry.height)
    transition.screenCorner = geometry.screenCorner
    transition.barTop = geometry.insets.barTopFromBottom
    transition.spacesInBar = { [weak deck] in deck?.snapshot.syncOn ?? false }
    transition.reduceMotion = reduceMotion
    transition.cardFrameFor = { [weak deck] id in
      guard let deck else { return nil }
      deck.enter(focusing: id)
      guard let index = deck.tabs.firstIndex(where: { $0.id == id }) else { return nil }
      let scroll = DeckGeometry.openingScroll(index: index, count: deck.tabs.count)
      deck.scroll.set(Double(scroll))
      return geometry.cardFrame(CGFloat(index) - scroll)
    }
    app.toastAnchor = .barTop(fromBottom: geometry.insets.barTopFromBottom)
    actions.open = { tab, frame in open(tab, from: frame, geometry: geometry) }
    actions.close = close
    actions.copy = { tab in
      DeckPasteboard.copy(tab.url, isPrivate: tab.isPrivate)
      app.toasts.show(.copiedLink())
    }
    actions.pin = { [weak deck] tab in deck?.togglePin(tab) }
    actions.move = { [weak deck] tab, space in
      withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck?.moveToSpace(tab, to: space) }
    }
    actions.beginDrag = { [weak deck] tab in deck?.beginDrag(tab.id) }
    actions.group = { [weak deck] tab, command in
      withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck?.perform(command, for: tab) }
    }
  }

  private func open(_ tab: DeckTab, from frame: CGRect, geometry: DeckGeometry) {
    guard openingTab == nil else { return }
    if case .landingInDeck = controller.transition.phase { controller.transition.hurryLanding() }
    controller.deck.scroll.stop()
    openingTab = tab
    let corner = controller.deck.layout == .grid ? DeckGridLayout(geometry: geometry).corner : geometry.cardCorner * frame.width / geometry.cardWidth
    let deck = controller.deck
    guard !tab.url.isEmpty else {
      controller.transition.openCard(tabID: tab.id, cardFrame: frame, cardCorner: corner) {
        deck.open(tab)
        openingTab = nil
      }
      return
    }
    controller.transition.openCard(tabID: tab.id, cardFrame: frame, cardCorner: corner) {
      openingTab = nil
    }
    if !deck.open(tab) {
      controller.transition.finish()
      openingTab = nil
    }
  }

  private func close(_ tab: DeckTab) {
    withAnimation((controller.deck.layout == .grid ? Motion.snap : Motion.layout).animation(reduceMotion: reduceMotion)) {
      controller.deck.close(tab.id)
    }
  }

  private func toggleSide() {
    withAnimation(Motion.fade) {
      controller.deck.switchSide()
    }
    app.isIncognito = controller.deck.side.isIncognito
  }

  private func newTab(_ incognito: Bool) {
    app.isIncognito = incognito
    app.selectTab(id: nil)
    app.send(.openSearch(SearchSession(anchor: .startPlus, incognito: incognito)))
  }
}
#endif
