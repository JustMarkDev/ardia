#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckGridView: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let hiddenID: String?
  let openingID: String?
  let morph: Namespace.ID?
  let actions: DeckCardActions
  let onBackgroundTap: () -> Void

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var position = ScrollPosition(idType: String.self)
  @State private var slack: CGFloat = 0

  var body: some View {
    let layout = DeckGridLayout(geometry: geometry)
    let columns = Array(repeating: GridItem(.fixed(layout.columnWidth), spacing: DeckGridLayout.columnSpacing, alignment: .top), count: layout.columns)
    ScrollView(.vertical) {
      LazyVGrid(columns: columns, spacing: DeckGridLayout.rowSpacing) {
        ForEach(deck.tabs) { tab in
          DeckGridTile(
            tab: tab,
            layout: layout,
            isSelected: tab.id == deck.snapshot.selectedId,
            isHidden: tab.id == hiddenID || tab.id == openingID || (tab.id == deck.draggingID && Self.tracksDragSessions),
            isCovered: deck.menuCoveredID == tab.id,
            thumbnails: thumbnails,
            snapshot: deck.snapshot,
            morph: morph,
            actions: actions,
            onSwipeClose: { dx, velocity in swipeClose(tab, dx: dx, velocity: velocity, width: layout.columnWidth) }
          )
          .dropDestination(for: URL.self) { urls, _ in drop(urls, on: tab.id) }
          .modifier(DeckDropHover(deck: deck, target: tab.id, reflow: reflow))
        }
      }
      .padding(.horizontal, layout.side)
      .padding(.top, DeckGridLayout.topPadding)
      .padding(.bottom, slack)
      .scrollTargetLayout()
    }
    .scrollPosition($position, anchor: .center)
    .contentMargins(.top, layout.top, for: .scrollContent)
    .contentMargins(.bottom, layout.bottom, for: .scrollContent)
    .onScrollGeometryChange(for: CGFloat.self) { scroll in
      -scroll.contentOffset.y
    } action: { _, top in
      deck.gridContentTop = top
      deck.gridScrollReady = true
    }
    .modifier(DeckGridFade(layout: layout))
    .scrollIndicators(.hidden)
    .scrollDismissesKeyboard(.immediately)
    .contentShape(.rect)
    .gesture(SpatialTapGesture().onEnded { tap in
      let contentTop = deck.gridContentTop
      let point = CGPoint(x: tap.location.x, y: tap.location.y - contentTop)
      if layout.isBackground(point, count: deck.tabs.count, contentTop: contentTop, geometry: geometry) { onBackgroundTap() }
    })
    .onAppear {
      if let selected = deck.snapshot.selectedId, deck.tabs.contains(where: { $0.id == selected }) {
        position.scrollTo(id: selected, anchor: .center)
      } else if let last = deck.tabs.last {
        position.scrollTo(id: last.id, anchor: .center)
      }
    }
    .onChange(of: deck.tabs.count) { old, new in absorbLostRows(from: old, to: new, layout: layout) }
    .onChange(of: deck.query) { _, _ in
      if let last = deck.tabs.last { position.scrollTo(id: last.id) }
    }
  }

  private var reflow: Animation { Motion.snap.animation(reduceMotion: reduceMotion) }

  private func absorbLostRows(from old: Int, to new: Int, layout: DeckGridLayout) {
    let lost = layout.rows(count: old) - layout.rows(count: new)
    guard lost > 0 else { return }
    var still = Transaction()
    still.disablesAnimations = true
    withTransaction(still) { slack += CGFloat(lost) * (layout.cellHeight + DeckGridLayout.rowSpacing) }
    withAnimation(reflow) { slack = 0 }
  }

  static var tracksDragSessions: Bool {
    if #available(iOS 27, *) { true } else { false }
  }

  private func drop(_ urls: [URL], on target: String) {
    deck.beginArmedDrag()
    guard deck.draggingID != nil else {
      deck.openDropped(urls)
      return
    }
    withAnimation(reflow) {
      deck.dragOver(target)
      deck.landDrag()
      if !Self.tracksDragSessions { deck.endDrag(landed: true) }
    }
  }

  private func swipeClose(_ tab: DeckTab, dx: CGFloat, velocity: CGFloat, width: CGFloat) {
    let distance = DeckGridLayout.swipeDepartureOffset(dx: dx, width: width)
    let animation = reduceMotion ? Motion.fade : Motion.handoff.animation(velocity: Double(velocity), over: Double(distance))
    withAnimation(animation) { deck.close(tab.id) }
  }
}
struct DeckGridFade: ViewModifier {
  let layout: DeckGridLayout

  func body(content: Content) -> some View {
    content.mask {
      VStack(spacing: 0) {
        Color.clear.frame(height: max(layout.top - DeckGridLayout.headerFade, 0))
        LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
          .frame(height: DeckGridLayout.headerFade)
        Rectangle()
      }
    }
  }
}

struct DeckGridPeek: View {
  let tabs: [DeckTab]
  let contentTop: CGFloat
  let side: DeckSide
  var hasGroups = false
  let snapshot: DeckSnapshot
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails

  @State private var actions = DeckCardActions()

  var body: some View {
    let layout = DeckGridLayout(geometry: geometry)
    ZStack(alignment: .topLeading) {
      Color.clear
      ForEach(layout.visibleSlots(count: tabs.count, contentTop: contentTop, height: geometry.height, width: geometry.width), id: \.index) { slot in
        let tab = tabs[slot.index]
        DeckGridTile(
          tab: tab,
          layout: layout,
          isSelected: tab.id == snapshot.selectedId,
          isHidden: false,
          isInteractive: false,
          thumbnails: thumbnails,
          snapshot: snapshot,
          morph: nil,
          actions: actions,
          onSwipeClose: { _, _ in }
        )
        .frame(width: layout.columnWidth, height: layout.cellHeight, alignment: .top)
        .position(x: slot.center.x, y: slot.center.y)
      }
    }
    .frame(width: geometry.width, height: geometry.height)
    .modifier(DeckGridFade(layout: layout))
    .overlay {
      if tabs.isEmpty {
        DeckEmptyState(side: side, query: "", hasGroups: hasGroups)
          .position(x: geometry.width / 2, y: geometry.cardCenterY - 64)
      }
    }
    .accessibilityHidden(true)
  }
}

struct DeckDropHover: ViewModifier {
  let deck: DeckModel
  let target: String
  let reflow: Animation

  func body(content: Content) -> some View {
    if #available(iOS 27, *) {
      content.onDropSessionUpdated { session in
        guard session.phase == .entering else { return }
        deck.beginArmedDrag()
        guard deck.draggingID != nil else { return }
        withAnimation(reflow) { _ = deck.dragOver(target) }
      }
    } else {
      content
    }
  }
}
#endif
