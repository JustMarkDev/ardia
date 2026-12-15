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
      }
      DeckShifted(deck: deck, geometry: geometry) { shift in
        cards(shift: shift)
      }
      if let tab = openingTab, let pose = transition.pose {
        DeckOpeningCard(tab: tab, pose: pose, progress: transition.progress, thumbnails: thumbnails)
      }
      DeckChromeLayer(deck: deck, transition: transition, geometry: geometry, onIncognito: onIncognito, onNewTab: onNewTab)
    }
    .environment(\.colorScheme, incognito ? .dark : scheme)
    .frame(width: geometry.width, height: geometry.height)
    .dropDestination(for: URL.self) { urls, _ in
      deck.openDropped(urls)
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
            tuckReveal: transition.tuckReveal,
            shift: shift,
            morph: morph,
            actions: actions
          )
          .contentShape(.rect)
          .onTapGesture(coordinateSpace: .local) { location in tap(at: location) }
          .gesture(
            DeckPanGesture(
              shouldBegin: { point in driver.shouldBegin(at: point, deck: deck, geometry: geometry) },
              onTouch: { point in driver.press(at: point, deck: deck, geometry: geometry) },
              onEvent: { event in driver.handle(event, deck: deck, geometry: geometry, reduceMotion: reduceMotion) }
            )
          )
        case .grid:
          DeckGridView(
            deck: deck,
            geometry: geometry,
            thumbnails: thumbnails,
            openingID: openingTab?.id,
            morph: morph,
            actions: actions
          )
          .offset(x: shift)
        }
      }
      if deck.tabs.isEmpty {
        DeckEmptyState(side: deck.side, query: deck.query, hasGroups: !deck.groups.isEmpty)
          .position(x: geometry.width / 2 + shift, y: geometry.cardCenterY - 64)
          .allowsHitTesting(false)
      }
      if let neighbour = DeckSurfaceBackdrop.neighbourIndex(deck: deck, shift: shift) {
        DeckNeighbourPeek(
          tabs: deck.tabs(inSpaceAt: neighbour),
          scroll: deck.restingScroll(inSpaceAt: neighbour),
          snapshot: deck.snapshot,
          geometry: geometry,
          thumbnails: thumbnails
        )
        .offset(x: shift + (shift < 0 ? geometry.width : -geometry.width))
        .allowsHitTesting(false)
      }
    }
  }

  private func tap(at location: CGPoint) {
    deck.press(nil)
    let scroll = CGFloat(deck.scroll.value)
    let tabs = deck.tabs
    for index in stride(from: tabs.count - 1, through: 0, by: -1) {
      let relative = CGFloat(index) - scroll
      if geometry.closeHit(relative, isLast: index == tabs.count - 1, at: location), index == deck.focusedIndex {
        actions.close(tabs[index])
        return
      }
    }
    guard let index = geometry.cardIndex(at: location, count: tabs.count, scroll: scroll) else { return }
    actions.open(tabs[index], geometry.cardFrame(CGFloat(index) - scroll))
  }
}

private struct DeckDragSessionEnd: ViewModifier {
  let deck: DeckModel

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  func body(content: Content) -> some View {
    if #available(iOS 27, *) {
      content.onDragSessionUpdated { session in
        guard case .ended(let operation) = session.phase else { return }
        withAnimation(Motion.snap.animation(reduceMotion: reduceMotion)) {
          deck.endDrag(landed: operation == .move || operation == .copy)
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
    content(deck.isSpacePaging ? CGFloat(deck.spaceShift.value) : 0)
  }
}

private struct DeckSurfaceBackdrop: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let shift: CGFloat
  let incognito: Bool

  @Environment(AppModel.self) private var app

  static func neighbourIndex(deck: DeckModel, shift: CGFloat) -> Int? {
    guard deck.isSpacePaging, shift != 0 else { return nil }
    let index = deck.snapshot.currentSpaceIndex + (shift < 0 ? 1 : -1)
    return deck.snapshot.spaces.indices.contains(index) ? index : nil
  }

  var body: some View {
    ZStack {
      DeckBackdrop(look: app.spaceLook, incognito: false)
      if let neighbour = Self.neighbourIndex(deck: deck, shift: shift) {
        DeckBackdrop(look: deck.snapshot.spaces[neighbour].look, incognito: false)
          .opacity(SpacePaging.revealed(shift: shift, width: geometry.width))
      }
      DeckBackdrop(look: app.spaceLook, incognito: true)
        .opacity(incognito ? 1 : 0)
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

  @State private var actions = DeckCardActions()

  var body: some View {
    let range = geometry.mountedRange(scroll: scroll, count: tabs.count)
    ZStack(alignment: .topLeading) {
      Color.clear
      ForEach(range, id: \.self) { index in
        let tab = tabs[index]
        let relative = CGFloat(index) - scroll
        DeckCardView(
          tab: tab,
          placement: DeckCardPlacement(
            frame: geometry.cardFrame(relative),
            scale: geometry.pileScale(relative),
            header: geometry.header(relative, isLast: index == tabs.count - 1),
            headerOpacity: 1,
            zIndex: Double(index)
          ),
          size: CGSize(width: geometry.cardWidth, height: geometry.cardHeight),
          corner: geometry.cardCorner,
          isSelected: false,
          isHidden: false,
          isPressed: false,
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
        DeckEmptyState(side: .normal, query: "")
          .position(x: geometry.width / 2, y: geometry.cardCenterY - 64)
      }
    }
    .accessibilityHidden(true)
  }
}

struct DeckOpeningCard: View {
  let tab: DeckTab
  let pose: DeckTransitionPose
  let progress: CGFloat
  let thumbnails: TabThumbnails

  @Environment(\.displayScale) private var displayScale

  var body: some View {
    let frame = pose.frame(at: progress)
    let corner = pose.corner(at: progress)
    DeckCardFace(tab: tab, thumbnails: thumbnails, pixelWidth: Int(pose.pageFrame.width * displayScale))
      .frame(width: frame.width, height: frame.height)
      .clipShape(RoundedRectangle(cornerRadius: corner, style: .continuous))
      .background {
        DeckCardShadow(corner: corner, opacity: DeckCardShadow.opacity * Float(progress))
          .allowsHitTesting(false)
          .accessibilityHidden(true)
      }
      .position(x: frame.midX, y: frame.midY)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }
}
#endif
