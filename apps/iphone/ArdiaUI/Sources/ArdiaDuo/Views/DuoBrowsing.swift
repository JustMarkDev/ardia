#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI
import UIKit

struct DuoBrowsing: View {
  let entry: DuoEntry
  @Environment(AppModel.self) private var model
  @Environment(\.screenLayout) private var layout
  @Environment(\.duoPageEdge) private var pageEdge
  @Environment(\.colorScheme) private var scheme
  @Environment(\.scenePhase) private var scenePhase
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var sidebar = DuoSidebarState.shared
  @State private var liveOwner = UUID()
  private let session = WebSession.shared

  var body: some View {
    GeometryReader { proxy in
      let insets = proxy.safeAreaInsets
      let screen = CGSize(width: proxy.size.width + insets.leading + insets.trailing, height: proxy.size.height + insets.top + insets.bottom)
      let fold = layout.fold
      let edge = fold == nil ? pageEdge : DuoMetrics.splitCardEdge
      let card = fold.map { DuoMetrics.splitCardFrame(width: screen.width, insets: insets, fold: $0) }
        ?? DuoMetrics.wideCardFrame(screen: screen, insets: insets, bordered: edge.bordered)
      let toolbar = DuoMetrics.toolbarFrame(card: card)
      ZStack(alignment: .topLeading) {
        SpaceGradient(look: model.spaceLook, incognito: incognito, dark: scheme == .dark)
        DuoPageCard(core: shownTab, session: session, edge: edge, bottomInset: max(card.maxY - (screen.height - insets.bottom), 0))
          .placed(card)
          .accessibilityHidden(sidebar.isShown && fold == nil)
        DuoToolbar(
          core: shownTab,
          session: session,
          width: toolbar.width,
          showsAddress: fold == nil,
          sidebarShown: sidebar.isShown,
          toggleSidebar: { show(!sidebar.isShown) }
        )
        .placed(toolbar)
        zapBar(card: card, bottomInset: max(card.maxY - (screen.height - insets.bottom), 0))
          .accessibilityHidden(sidebar.isShown && fold == nil)
        if let peek = session.peek, let shownTab, peek.sourceID == shownTab.id {
          peekStage(peek, card: card, edge: edge, bottomInset: max(card.maxY - (screen.height - insets.bottom), 0))
            .accessibilityHidden(sidebar.isShown && fold == nil)
        }
        if let fold {
          DuoSidebar(variant: .panel, close: {})
            .padding(.bottom, insets.bottom)
            .placed(DuoMetrics.splitPanelFrame(screen: screen, fold: fold))
        } else {
          overlay(frame: DuoMetrics.sidebarFrame(screen: screen, insets: insets), screen: screen)
        }
        summary(screen: screen, insets: insets)
        if let shownTab {
          DuoHandoff(core: shownTab, session: session)
        }
      }
      .animation(.smooth(duration: 0.5), value: shownPage?.state.summary == nil)
      .frame(width: screen.width, height: screen.height, alignment: .topLeading)
      .incognitoGlassScheme(incognito)
      .ignoresSafeArea()
    }
    .ignoresSafeArea(.keyboard)
    .onAppear {
      session.attach(model)
      arrive()
    }
    .onChange(of: model.tabs, initial: true) { _, tabs in session.sync(with: tabs) }
    .onChange(of: model.selectedTab?.id) { previous, _ in
      if let previous { session.existingTab(previous)?.finishElementZap() }
    }
    .onChange(of: model.selectedTab?.id, initial: true) { _, _ in
      if let selected = model.selectedTab, selected.hasPage { _ = session.show(selected, owner: liveOwner) }
    }
    .onChange(of: shownTab?.id) { _, id in
      if let peek = session.peek, peek.sourceID != id { session.closePeek() }
    }
    .onChange(of: model.shell.search != nil) { _, searching in
      if searching { show(false) }
    }
    .onChange(of: layout.fold == nil) { _, _ in show(false) }
    .onChange(of: scenePhase) { _, phase in
      if phase == .background { session.sceneDidEnterBackground() }
    }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
      session.didReceiveMemoryWarning()
    }
    .onDisappear {
      shownPage?.finishElementZap()
      session.parkLive(owner: liveOwner)
    }
  }

  private var incognito: Bool { model.selectedTab?.isPrivate ?? model.isIncognito }

  private var shownPage: WebTab? { shownTab.flatMap { session.existingTab($0.id) } }

  private func peekStage(_ peek: PagePeek, card: CGRect, edge: DuoMetrics.CardEdge, bottomInset: CGFloat) -> some View {
    let margin = PeekMetrics.duoMargin
    return PeekStage(
      peek: peek,
      session: session,
      region: card,
      card: PeekMetrics.cardFrame(region: card, insets: EdgeInsets(top: 0, leading: 0, bottom: bottomInset, trailing: 0), margin: margin),
      corner: PeekMetrics.corner(outer: edge.radius, margin: margin),
      tabCorner: edge.radius,
      tabTopInset: DuoMetrics.toolbarClearance,
      tabBottomInset: 0
    )
    .id(peek.id)
  }

  private func zapBar(card: CGRect, bottomInset: CGFloat) -> some View {
    let tab = shownPage
    let zapping = tab?.state.isZapping ?? false
    return ZStack(alignment: .bottom) {
      if let tab, zapping {
        ElementZapBar(tab: tab, maxWidth: max(card.width - Spacing.page * 2, 0))
          .padding(.bottom, bottomInset + Spacing.small)
          .transition(.opacity.combined(with: .offset(y: Spacing.medium)))
      }
    }
    .frame(width: max(card.width, 0), height: max(card.height, 0), alignment: .bottom)
    .position(x: card.midX, y: card.midY)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: zapping)
  }

  @ViewBuilder
  private func summary(screen: CGSize, insets: EdgeInsets) -> some View {
    if let tab = shownPage, let summary = tab.state.summary {
      let page = tab.state
      SummaryStage(
        phase: summary, title: page.title, host: page.barHost, isPrivate: page.isPrivate,
        snapshot: page.summarySnapshot, look: model.spaceLook,
        share: { text in TextShare.present(text) },
        close: { withAnimation(.smooth(duration: 0.45)) { tab.closeSummary() } }
      )
      .safeAreaPadding(insets)
      .placed(CGRect(origin: .zero, size: screen))
      .transition(.opacity.combined(with: .scale(scale: 0.96)))
      .zIndex(5)
    }
  }

  private var shownTab: CoreTab? {
    guard model.shell.surface != .start, let tab = model.selectedTab, tab.hasPage else { return nil }
    return tab
  }

  private func arrive() {
    guard entry == .deck else { return }
    if layout.fold == nil { show(true) }
    if DuoSidebarState.handsDeckBack(surface: model.shell.surface, selected: model.selectedTab) {
      model.send(.closeDeck(selectedHasPage: true))
    }
  }

  private func show(_ shown: Bool) {
    if DuoSidebarState.leavesDeck(hiding: !shown, surface: model.shell.surface, selected: model.selectedTab) {
      model.send(.closeDeck(selectedHasPage: false))
    }
    withAnimation(reduceMotion ? Motion.fade : Motion.layout.animation) { sidebar.show(shown) }
  }

  @ViewBuilder
  private func overlay(frame: CGRect, screen: CGSize) -> some View {
    let shown = sidebar.isShown
    Button {
      show(false)
    } label: {
      DuoInk.pageDim
        .frame(width: screen.width, height: screen.height)
        .contentShape(.rect)
    }
    .buttonStyle(ScrimDismissStyle())
    .opacity(shown ? 1 : 0)
    .allowsHitTesting(shown)
    .accessibilityLabel("Hide Sidebar")
    .accessibilityHidden(!shown)
    DuoSidebar(variant: .overlay, close: { show(false) })
      .placed(frame)
      .offset(x: shown || reduceMotion ? 0 : -frame.maxX)
      .opacity(shown ? 1 : 0)
      .allowsHitTesting(shown)
      .accessibilityHidden(!shown)
  }
}

private struct DuoHandoff: View {
  let core: CoreTab
  let session: WebSession

  var body: some View {
    let page = session.existingTab(core.id)?.state
    let webpage = page.flatMap { HandoffRules.webpage($0.shareableURL, isPrivate: $0.isPrivate) }
    Color.clear
      .frame(width: 0, height: 0)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
      .userActivity(NSUserActivityTypeBrowsingWeb, isActive: webpage != nil) { activity in
        activity.webpageURL = webpage
        activity.title = page?.title
        activity.targetContentIdentifier = core.id
        activity.isEligibleForHandoff = true
        activity.isEligibleForSearch = false
        activity.isEligibleForPrediction = false
        activity.isEligibleForPublicIndexing = false
      }
  }
}

private struct ScrimDismissStyle: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
  }
}

struct DuoPageCard: View {
  let core: CoreTab?
  let session: WebSession
  let edge: DuoMetrics.CardEdge
  let bottomInset: CGFloat
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: edge.radius, style: .continuous)
    ZStack {
      ColorRoles.canvasSurface.color
      if let core {
        page(core)
      }
    }
    .clipShape(shape)
    .background {
      if edge.bordered {
        shape.fill(ColorRoles.canvasSurface.color)
          .shadow(color: DuoInk.cardShadow(dark: scheme == .dark), radius: DuoInk.cardShadowRadius, y: DuoInk.cardShadowDrop)
      }
    }
  }

  private func page(_ core: CoreTab) -> some View {
    let tab = session.tab(for: core)
    let page = tab.state
    return ZStack {
      if tab.webView != nil {
        WebPageView(tab: tab, topInset: DuoMetrics.toolbarClearance, bottomInset: 0)
          .id(page.isLoaded ? "loaded" : "unloaded")
      }
      if !page.hasPainted || page.isFloatingVideo || !page.isOnScreen, let image = session.snapshots.snapshot(for: core.id) {
        image.resizable().aspectRatio(contentMode: .fill).frame(maxHeight: .infinity, alignment: .top)
          .transition(.opacity.animation(Motion.fade))
      }
      if let failure = page.failure {
        PageFailureView(failure: failure, isRetrying: page.isRetrying, retry: { tab.reload() }, visitAnyway: { tab.visitDespiteCertificate() })
          .padding(.top, DuoMetrics.toolbarClearance)
          .padding(.bottom, bottomInset)
          .background(ColorRoles.canvasSurface.color)
      }
      if let offer = page.saveOffer {
        PasswordSaveBanner(offer: offer) { choice in
          withAnimation(reduceMotion ? Motion.fade : Motion.depart.animation) { tab.answerSave(offer, save: choice ?? false) }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.top, DuoMetrics.toolbarClearance + Spacing.tight)
        .transition(.opacity.combined(with: .offset(y: -18)))
      }
    }
    .animation(.easeOut(duration: 0.22), value: page.saveOffer)
    .overlay(alignment: .bottom) {
      if let offer = page.loginOffer {
        PasswordFillPill(offer: offer, fill: { tab.fill($0) }, dismiss: { tab.dismissLoginOffer() })
          .padding(.bottom, bottomInset + 10)
          .transition(.opacity)
      }
    }
    .modifier(PageRequestPresenter(page: page))
  }
}

extension View {
  func placed(_ frame: CGRect) -> some View {
    self.frame(width: max(frame.width, 0), height: max(frame.height, 0))
      .position(x: frame.midX, y: frame.midY)
  }
}
#endif
