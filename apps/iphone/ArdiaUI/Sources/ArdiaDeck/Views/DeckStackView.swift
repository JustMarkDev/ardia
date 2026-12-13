#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckStackView: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let hiddenID: String?
  let openingID: String?
  let openingProgress: CGFloat
  let shift: CGFloat
  let morph: Namespace.ID?
  let actions: DeckCardActions

  var body: some View {
    ZStack(alignment: .topLeading) {
      Color.clear
      DeckStackCards(
        deck: deck,
        geometry: geometry,
        thumbnails: thumbnails,
        hiddenID: hiddenID,
        openingID: openingID,
        openingProgress: openingProgress,
        shift: shift,
        morph: morph,
        actions: actions
      )
      ForEach(deck.flights) { flight in
        DeckFlightCard(flight: flight, geometry: geometry, thumbnails: thumbnails, snapshot: deck.snapshot, actions: actions)
      }
    }
    .frame(width: geometry.width, height: geometry.height)
    .accessibilityElement(children: .contain)
    .accessibilityScrollAction { edge in scrollOne(edge) }
    .accessibilityRotor(DeckCopy.tabs) {
      ForEach(Array(deck.tabs.enumerated()), id: \.element.id) { index, tab in
        AccessibilityRotorEntry(tab.isPrivate ? DeckCopy.incognitoTab : tab.displayTitle, id: tab.id) {
          deck.scroll.set(Double(index))
        }
      }
    }
  }

  private func scrollOne(_ edge: Edge) {
    let target = deck.focusedIndex + (edge == .trailing ? 1 : -1)
    guard deck.tabs.indices.contains(target) else { return }
    deck.scroll.animate(to: Double(target), token: Motion.layout)
  }
}

private struct DeckStackCards: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let hiddenID: String?
  let openingID: String?
  let openingProgress: CGFloat
  let shift: CGFloat
  let morph: Namespace.ID?
  let actions: DeckCardActions

  var body: some View {
    let tabs = deck.tabs
    let range = geometry.mountedRange(scroll: CGFloat(deck.scroll.value), count: tabs.count)
    let openingIndex = openingID.flatMap { id in tabs.firstIndex { $0.id == id } }
    ForEach(range, id: \.self) { index in
      let tab = tabs[index]
      DeckCardSlot(
        deck: deck,
        tab: tab,
        index: index,
        isLast: index == tabs.count - 1,
        geometry: geometry,
        thumbnails: thumbnails,
        isHidden: tab.id == hiddenID || tab.id == openingID,
        slide: shift + (openingIndex.map { index > $0 ? (1 - openingProgress) * geometry.width : 0 } ?? 0),
        headerFade: openingID == nil ? 1 : min(max((openingProgress - 0.7) / 0.3, 0), 1),
        morph: morph,
        actions: actions
      )
      .id(tab.id)
    }
  }
}

private struct DeckCardSlot: View {
  let deck: DeckModel
  let tab: DeckTab
  let index: Int
  let isLast: Bool
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let isHidden: Bool
  let slide: CGFloat
  let headerFade: CGFloat
  let morph: Namespace.ID?
  let actions: DeckCardActions

  var body: some View {
    let relative = CGFloat(index) - CGFloat(deck.scroll.value)
    let lift: CGFloat = deck.liftedID == tab.id ? CGFloat(deck.liftOffset.value) : 0
    DeckCardView(
      tab: tab,
      placement: DeckCardPlacement(
        frame: geometry.cardFrame(relative, lift: lift).offsetBy(dx: slide, dy: 0),
        scale: geometry.pileScale(relative),
        header: geometry.header(relative, isLast: isLast),
        headerOpacity: DeckHeaderLayout.liftFade(lift) * headerFade,
        zIndex: Double(index)
      ),
      size: CGSize(width: geometry.cardWidth, height: geometry.cardHeight),
      corner: geometry.cardCorner,
      isSelected: tab.id == deck.snapshot.selectedId,
      isHidden: isHidden,
      isPressed: deck.pressedID == tab.id,
      thumbnails: thumbnails,
      snapshot: deck.snapshot,
      morph: morph,
      actions: actions
    )
  }
}

private struct DeckFlightCard: View {
  let flight: DeckFlying
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let actions: DeckCardActions

  var body: some View {
    let offset = CGFloat(flight.offset.value)
    DeckCardView(
      tab: flight.tab,
      placement: DeckCardPlacement(
        frame: geometry.cardFrame(flight.relative, lift: offset),
        scale: geometry.pileScale(flight.relative),
        header: geometry.header(flight.relative, isLast: false),
        headerOpacity: DeckHeaderLayout.liftFade(offset),
        zIndex: 10_000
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
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }
}
#endif
