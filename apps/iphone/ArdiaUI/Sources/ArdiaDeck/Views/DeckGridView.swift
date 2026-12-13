#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckGridView: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let openingID: String?
  let morph: Namespace.ID?
  let actions: DeckCardActions

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var position = ScrollPosition(idType: String.self)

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
            isHidden: tab.id == openingID || (tab.id == deck.draggingID && Self.tracksDragSessions),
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
      .scrollTargetLayout()
    }
    .scrollPosition($position, anchor: .center)
    .contentMargins(.top, layout.top, for: .scrollContent)
    .contentMargins(.bottom, layout.bottom, for: .scrollContent)
    .mask {
      VStack(spacing: 0) {
        Color.clear.frame(height: max(layout.top - DeckGridLayout.headerFade, 0))
        LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
          .frame(height: DeckGridLayout.headerFade)
        Rectangle()
      }
    }
    .scrollIndicators(.hidden)
    .scrollDismissesKeyboard(.immediately)
    .onAppear {
      if let selected = deck.snapshot.selectedId, deck.tabs.contains(where: { $0.id == selected }) {
        position.scrollTo(id: selected, anchor: .center)
      }
    }
    .onChange(of: deck.query) { _, _ in
      if let last = deck.tabs.last { position.scrollTo(id: last.id) }
    }
  }

  private var reflow: Animation { Motion.snap.animation(reduceMotion: reduceMotion) }

  static var tracksDragSessions: Bool {
    if #available(iOS 27, *) { true } else { false }
  }

  private func drop(_ urls: [URL], on target: String) {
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
struct DeckDropHover: ViewModifier {
  let deck: DeckModel
  let target: String
  let reflow: Animation

  func body(content: Content) -> some View {
    if #available(iOS 27, *) {
      content.onDropSessionUpdated { session in
        guard session.phase == .entering, deck.draggingID != nil else { return }
        withAnimation(reflow) { _ = deck.dragOver(target) }
      }
    } else {
      content
    }
  }
}
#endif
