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
  let pullProgress: CGFloat
  let pulledPose: DeckTransitionPose?
  let pulledUnderlay: CGRect?
  let tuckReveal: CGFloat?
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
        pullProgress: pullProgress,
        pulledPose: pulledPose,
        pulledUnderlay: pulledUnderlay,
        tuckReveal: tuckReveal,
        shift: shift,
        morph: morph,
        actions: actions
      )
      ForEach(deck.flights) { flight in
        DeckFlightCard(flight: flight, geometry: geometry, thumbnails: thumbnails, snapshot: deck.snapshot, shift: shift, actions: actions)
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
  let pullProgress: CGFloat
  let pulledPose: DeckTransitionPose?
  let pulledUnderlay: CGRect?
  let tuckReveal: CGFloat?
  let shift: CGFloat
  let morph: Namespace.ID?
  let actions: DeckCardActions

  var body: some View {
    let tabs = deck.tabs
    let range = geometry.mountedRange(scroll: CGFloat(deck.scroll.value), count: tabs.count)
    let openingIndex = openingID.flatMap { id in tabs.firstIndex { $0.id == id } }
    let pulledIndex = hiddenID.flatMap { id in tabs.firstIndex { $0.id == id } }
    let covering = Set((openingIndex ?? pulledIndex).map { geometry.coverIndices(over: $0, count: tabs.count, scroll: CGFloat(deck.scroll.value), offset: deck.gapOffset(at:)) } ?? [])
    let coverProgress = openingIndex == nil ? pullProgress : openingProgress
    ForEach(deck.mountedCards(in: range)) { card in
      let index = card.index
      let tab = card.tab
      DeckCardSlot(
        deck: deck,
        tab: tab,
        index: index,
        isLast: index == tabs.count - 1,
        geometry: geometry,
        thumbnails: thumbnails,
        isHidden: tab.id == hiddenID || tab.id == openingID,
        slide: shift + (covering.contains(index) ? DeckPull.coverSlide(progress: coverProgress, width: geometry.width) : 0),
        headerFade: headerFade(for: tab.id),
        tuck: tuckReveal.flatMap { reveal in
          pulledIndex.flatMap { pulled in
            pulled == index || covering.contains(index) ? nil : DeckCardTuck(
              behind: CGFloat(pulled) - CGFloat(deck.scroll.value) + deck.gapOffset(at: pulled),
              reveal: DeckPull.staggered(reveal, distance: abs(index - pulled))
            )
          }
        },
        morph: morph,
        actions: actions
      )
    }
    if let pulledIndex, let pulledPose, let pulledUnderlay, !covering.isEmpty, range.contains(pulledIndex) {
      DeckOpeningCard(tab: tabs[pulledIndex], pose: pulledPose, progress: pullProgress, thumbnails: thumbnails, shadowed: false)
        .clipShape(DeckUnderlayClip(rect: pulledUnderlay))
        .zIndex(Double(pulledIndex))
    }
  }
}

extension DeckStackCards {
  fileprivate func headerFade(for id: String) -> CGFloat {
    if id == openingID { return DeckHeaderLayout.departure(open: openingProgress) }
    if id == hiddenID { return DeckHeaderLayout.arrival(pull: pullProgress) }
    return 1
  }
}

nonisolated private struct DeckUnderlayClip: Shape {
  let rect: CGRect

  func path(in _: CGRect) -> Path {
    Path(rect)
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
  let tuck: DeckCardTuck?
  let morph: Namespace.ID?
  let actions: DeckCardActions

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let scroll = CGFloat(deck.scroll.value)
    let relative = CGFloat(index) - scroll + deck.gapOffset(for: tab.id)
    let lift = deck.lift(of: tab.id)
    let press = deck.pressScale(of: tab.id, reduceMotion: reduceMotion)
    let pose = geometry.cardPose(relative, covers: deck.headerCovers(at: index), lift: lift, slide: slide, tuck: tuck, press: press)
    let frame = pose.frame
    DeckCardView(
      tab: tab,
      placement: DeckCardPlacement(
        frame: frame,
        scale: pose.scale,
        header: pose.header,
        headerOpacity: deck.draggingID == tab.id ? 0 : DeckHeaderLayout.liftFade(lift) * headerFade * (tuck.map { min(max($0.reveal, 0), 1) } ?? 1),
        zIndex: Double(index),
        visibleWidth: visibleWidth(of: frame, scroll: scroll),
        dim: geometry.dim(relative),
        headerBottom: pose.headerBottom,
        headerScale: pose.headerScale,
        pressFade: reduceMotion ? 1 - DeckCardPlacement.reducedPressFade * deck.pressDepth(of: tab.id) : 1
      ),
      size: CGSize(width: geometry.cardWidth, height: geometry.cardHeight),
      corner: geometry.cardCorner,
      isSelected: tab.id == deck.snapshot.selectedId,
      isHidden: isHidden || deck.menuCoveredID == tab.id,
      thumbnails: thumbnails,
      snapshot: deck.snapshot,
      morph: morph,
      actions: actions,
      isInteractive: true
    )
  }
}

extension DeckCardSlot {
  fileprivate func visibleWidth(of frame: CGRect, scroll: CGFloat) -> CGFloat? {
    let tabs = deck.tabs
    guard tuck == nil, index + 1 < tabs.count else { return nil }
    let next = geometry.cardFrame(CGFloat(index + 1) - scroll + deck.gapOffset(for: tabs[index + 1].id)).offsetBy(dx: slide, dy: 0)
    return next.minX - frame.minX < frame.width ? next.minX - frame.minX : nil
  }
}

private struct DeckFlightCard: View {
  let flight: DeckFlying
  let geometry: DeckGeometry
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let shift: CGFloat
  let actions: DeckCardActions

  var body: some View {
    let offset = CGFloat(flight.offset.value)
    let pose = geometry.cardPose(flight.relative, isLast: flight.isLast, lift: offset, slide: shift)
    DeckCardView(
      tab: flight.tab,
      placement: DeckCardPlacement(
        frame: pose.frame,
        scale: pose.scale,
        header: pose.header,
        headerOpacity: DeckHeaderLayout.liftFade(offset),
        zIndex: flight.zIndex,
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
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }
}
#endif
