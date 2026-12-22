#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckSurface: View {
  let deck: DeckModel
  let transition: DeckPullTransition
  let thumbnails: TabThumbnails
  let geometry: DeckGeometry
  let driver: DeckStackDriver
  let openingTab: DeckTab?
  let actions: DeckCardActions
  let onIncognito: () -> Void
  let onNewTab: (Bool) -> Void

  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Namespace private var morph

  var body: some View {
    let incognito = deck.side.isIncognito
    ZStack {
      DeckShifted(deck: deck, geometry: geometry) { shift in
        DeckSurfaceBackdrop(deck: deck, geometry: geometry, shift: shift, incognito: incognito)
          .environment(\.colorScheme, scheme)
      }
      DeckShifted(deck: deck, geometry: geometry) { shift in
        cards(shift: shift)
      }
      if let tab = openingTab, let pose = transition.pose {
        DeckOpeningCard(tab: tab, pose: pose, progress: transition.progress, thumbnails: thumbnails)
          .frame(width: geometry.width, height: geometry.height)
          .clipShape(DeckUncovered(covers: transition.covers))
      }
      DeckChromeLayer(deck: deck, transition: transition, geometry: geometry, onIncognito: onIncognito, onNewTab: onNewTab)
    }
    .environment(\.colorScheme, incognito ? .dark : scheme)
    .frame(width: geometry.width, height: geometry.height)
    .dropDestination(for: URL.self) { urls, _ in
      deck.openDropped(urls)
    } isTargeted: { targeted in
      if targeted { deck.beginArmedDrag() }
    }
    .modifier(DeckDragSessionEnd(deck: deck))
    .modifier(DeckGroupEditorAlert(deck: deck))
  }


  private var hiddenID: String? {
    switch transition.phase {
    case .pulling(let id), .landingInDeck(let id), .returningToPage(let id): id
    case .idle, .openingCard: nil
    }
  }

  @ViewBuilder
  private func cards(shift: CGFloat) -> some View {
    ZStack {
      currentPage(shift: shift)
        .clipShape(DeckPageClip(dx: shift, bounded: DeckSurfaceBackdrop.hasPageBeside(deck: deck, shift: shift)))
      if let leaving = deck.leaving {
        DeckLeavingPeek(page: leaving, snapshot: deck.snapshot, layout: deck.layout, geometry: geometry, thumbnails: thumbnails)
          .environment(\.colorScheme, leaving.isIncognito ? .dark : scheme)
          .clipped()
          .offset(x: shift + leaving.placement * geometry.width)
          .allowsHitTesting(false)
      } else if let neighbour = DeckSurfaceBackdrop.neighbourIndex(deck: deck, shift: shift) {
        DeckNeighbourPeek(
          tabs: deck.tabs(inSpaceAt: neighbour),
          scroll: deck.restingScroll(inSpaceAt: neighbour),
          snapshot: deck.snapshot,
          geometry: geometry,
          thumbnails: thumbnails,
          offsets: deck.restingOffsets(inSpaceAt: neighbour)
        )
        .clipped()
        .offset(x: shift + (shift < 0 ? geometry.width : -geometry.width))
        .allowsHitTesting(false)
      }
    }
  }

  @ViewBuilder
  private func currentPage(shift: CGFloat) -> some View {
    ZStack {
      Group {
        switch deck.layout {
        case .stack:
          DeckStackView(
            deck: deck,
            geometry: geometry,
            thumbnails: thumbnails,
            hiddenID: hiddenID,
            openingID: openingTab?.id,
            openingProgress: openingTab == nil ? 0 : transition.progress,
            pullProgress: hiddenID == nil ? 1 : transition.progress,
            pulledPose: hiddenID == nil || reduceMotion ? nil : transition.pose,
            pulledUnderlay: DeckPull.underlay(covers: transition.covers),
            tuckReveal: transition.tuckReveal,
            shift: shift,
            morph: morph,
            actions: actions
          )
          .contentShape(.rect)
          .gesture(
            DeckPanGesture(
              shouldBegin: { point in driver.shouldBegin(at: unshifted(point), deck: deck, geometry: geometry) },
              onTouch: { point in driver.press(at: point.map(unshifted), deck: deck, geometry: geometry) },
              onTap: { point in tap(at: unshifted(point)) },
              onEvent: { event in driver.handle(unshifted(event), deck: deck, geometry: geometry, reduceMotion: reduceMotion) }
            )
          )
        case .grid:
          DeckGridView(
            deck: deck,
            geometry: geometry,
            thumbnails: thumbnails,
            hiddenID: hiddenID,
            openingID: openingTab?.id,
            morph: morph,
            actions: actions,
            onBackgroundTap: returnToPage
          )
          .id(deck.pageKey)
          .offset(x: shift)
        }
      }
      if deck.tabs.isEmpty {
        DeckEmptyState(side: deck.side, query: deck.query, hasGroups: !deck.groups.isEmpty)
          .position(x: geometry.width / 2 + shift, y: geometry.cardCenterY - 64)
          .allowsHitTesting(false)
          .transition(.opacity.animation(Motion.fade))
          .zIndex(-1)
      }
    }
  }

  private func unshifted(_ point: CGPoint) -> CGPoint {
    guard deck.isPageMoving else { return point }
    return CGPoint(x: point.x - CGFloat(deck.spaceShift.value), y: point.y)
  }

  private func unshifted(_ event: DeckPanEvent) -> DeckPanEvent {
    guard event.phase == .began else { return event }
    return DeckPanEvent(phase: event.phase, start: unshifted(event.start), translation: event.translation, velocity: event.velocity)
  }

  private func tap(at location: CGPoint) {
    deck.press(nil)
    deck.disarmDrag()
    guard !driver.swallowsTap else { return }
    let scroll = CGFloat(deck.scroll.value)
    let tabs = deck.tabs
    if let index = geometry.closeIndex(at: location, count: tabs.count, scroll: scroll, offset: deck.gapOffset(at:)) {
      actions.close(tabs[index])
      return
    }
    guard let index = geometry.cardIndex(at: location, count: tabs.count, scroll: scroll, offset: deck.gapOffset(at:)) else {
      if geometry.isBackground(location, count: tabs.count, scroll: scroll, offset: deck.gapOffset(at:), lift: { deck.lift(of: tabs[$0].id) }) {
        returnToPage()
      }
      return
    }
    guard let frame = deck.cardFrame(of: tabs[index].id, geometry: geometry) else { return }
    let shift = deck.isPageMoving ? CGFloat(deck.spaceShift.value) : 0
    actions.open(tabs[index], frame.offsetBy(dx: shift, dy: 0))
  }

  private func returnToPage() {
    guard let current = deck.currentCard(geometry: geometry) else { return }
    actions.open(current.tab, current.frame)
  }
}

private struct DeckDragSessionEnd: ViewModifier {
  let deck: DeckModel

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  func body(content: Content) -> some View {
    if #available(iOS 27, *) {
      content.onDragSessionUpdated { session in
        switch session.phase {
        case .initial, .active:
          deck.beginArmedDrag()
        case .ended(let operation):
          withAnimation(Motion.snap.animation(reduceMotion: reduceMotion)) {
            deck.endDrag(landed: operation == .move || operation == .copy)
          }
        default:
          break
        }
      }
    } else {
      content
    }
  }
}

private struct DeckShifted<Content: View>: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  @ViewBuilder let content: (CGFloat) -> Content

  var body: some View {
    content(deck.isPageMoving ? CGFloat(deck.spaceShift.value) : 0)
  }
}

private struct DeckSurfaceBackdrop: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let shift: CGFloat
  let incognito: Bool

  @Environment(AppModel.self) private var app

  static func hasPageBeside(deck: DeckModel, shift: CGFloat) -> Bool {
    deck.leaving != nil || neighbourIndex(deck: deck, shift: shift) != nil
  }

  static func neighbourIndex(deck: DeckModel, shift: CGFloat) -> Int? {
    guard deck.isSpacePaging, shift != 0 else { return nil }
    let index = deck.snapshot.currentSpaceIndex + (shift < 0 ? 1 : -1)
    return deck.snapshot.spaces.indices.contains(index) ? index : nil
  }

  var body: some View {
    let activeLook = deck.snapshot.currentSpace?.look ?? app.spaceLook
    ZStack {
      if let leaving = deck.leaving {
        DeckBackdrop(look: leaving.look ?? activeLook, incognito: leaving.isIncognito)
      } else if let neighbour = Self.neighbourIndex(deck: deck, shift: shift) {
        DeckBackdrop(look: deck.snapshot.spaces[neighbour].look, incognito: false)
      }
      DeckBackdrop(look: activeLook, incognito: incognito)
        .clipShape(DeckPageClip(dx: shift, bounded: Self.hasPageBeside(deck: deck, shift: shift)))
    }
  }
}

private struct DeckChromeLayer: View {
  let deck: DeckModel
  let transition: DeckPullTransition
  let geometry: DeckGeometry
  let onIncognito: () -> Void
  let onNewTab: (Bool) -> Void

  var body: some View {
    let chrome = chromeOpacity
    let bar = barOpacity
    DeckChrome(deck: deck, geometry: geometry, onIncognito: onIncognito, onNewTab: onNewTab, headerOpacity: chrome, barOpacity: bar)
      .allowsHitTesting(chrome > 0.99)
      .accessibilityHidden(chrome < 0.99)
  }

  private var barOpacity: CGFloat {
    guard let bar = transition.bar else { return chromeOpacity }
    return bar.handed ? 1 : 0
  }

  private var chromeOpacity: CGFloat {
    switch transition.phase {
    case .idle: 1
    case .pulling, .landingInDeck, .returningToPage, .openingCard:
      transition.progress >= 0.999 ? 1 : min(max((transition.progress - 0.6) / 0.4, 0), 1)
    }
  }
}

struct DeckNeighbourPeek: View {
  let tabs: [DeckTab]
  let scroll: CGFloat
  let snapshot: DeckSnapshot
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  var side: DeckSide = .normal
  var hasGroups = false
  var offsets: [String: CGFloat] = [:]

  @State private var actions = DeckCardActions()

  var body: some View {
    let range = geometry.mountedRange(scroll: scroll, count: tabs.count)
    ZStack(alignment: .topLeading) {
      Color.clear
      ForEach(range, id: \.self) { index in
        let tab = tabs[index]
        let relative = CGFloat(index) - scroll + (offsets[tab.id] ?? 0)
        let pose = geometry.cardPose(relative, isLast: index == tabs.count - 1)
        DeckCardView(
          tab: tab,
          placement: DeckCardPlacement(
            frame: pose.frame,
            scale: pose.scale,
            header: pose.header,
            headerOpacity: 1,
            zIndex: Double(index),
            dim: geometry.dim(relative),
            headerBottom: pose.headerBottom
          ),
          size: CGSize(width: geometry.cardWidth, height: geometry.cardHeight),
          corner: geometry.cardCorner,
          isSelected: false,
          isHidden: false,
          thumbnails: thumbnails,
          snapshot: snapshot,
          morph: nil,
          actions: actions
        )
      }
    }
    .frame(width: geometry.width, height: geometry.height)
    .overlay {
      if tabs.isEmpty {
        DeckEmptyState(side: side, query: "", hasGroups: hasGroups)
          .position(x: geometry.width / 2, y: geometry.cardCenterY - 64)
      }
    }
    .accessibilityHidden(true)
  }
}

nonisolated struct DeckPageClip: Shape {
  var dx: CGFloat
  var bounded = true

  var animatableData: CGFloat {
    get { dx }
    set { dx = newValue }
  }

  func path(in rect: CGRect) -> Path {
    guard bounded else { return Path(rect.insetBy(dx: -rect.width, dy: -rect.height)) }
    return Path(rect.offsetBy(dx: dx, dy: 0))
  }
}

struct DeckLeavingPeek: View {
  let page: DeckLeavingPage
  let snapshot: DeckSnapshot
  let layout: DeckLayoutMode
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails

  var body: some View {
    switch layout {
    case .stack:
      DeckNeighbourPeek(
        tabs: page.tabs, scroll: page.scroll, snapshot: snapshot, geometry: geometry, thumbnails: thumbnails,
        side: page.key.side, hasGroups: page.hasGroups, offsets: page.offsets
      )
    case .grid:
      DeckGridPeek(
        tabs: page.tabs, contentTop: page.gridContentTop, side: page.key.side, hasGroups: page.hasGroups,
        snapshot: snapshot, geometry: geometry, thumbnails: thumbnails
      )
    }
  }
}

nonisolated struct DeckUncovered: Shape {
  let covers: [DeckTransitionCover]

  func path(in rect: CGRect) -> Path {
    covers.reduce(Path(rect)) { visible, cover in
      visible.subtracting(Path(roundedRect: cover.frame, cornerRadius: cover.corner, style: .continuous))
    }
  }
}

struct DeckOpeningCard: View {
  let tab: DeckTab
  let pose: DeckTransitionPose
  let progress: CGFloat
  let thumbnails: TabThumbnails
  var shadowed = true

  @Environment(\.displayScale) private var displayScale

  var body: some View {
    let frame = pose.frame(at: progress)
    let corner = pose.corner(at: progress)
    DeckCardFace(tab: tab, thumbnails: thumbnails, pixelWidth: Int(pose.pageFrame.width * displayScale))
      .frame(width: frame.width, height: frame.height)
      .clipShape(RoundedRectangle(cornerRadius: corner, style: .continuous))
      .background {
        DeckCardShadow(corner: corner, opacity: shadowed ? DeckCardShadow.opacity * Float(progress) : 0)
          .allowsHitTesting(false)
          .accessibilityHidden(true)
      }
      .position(x: frame.midX, y: frame.midY)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }
}
#endif
