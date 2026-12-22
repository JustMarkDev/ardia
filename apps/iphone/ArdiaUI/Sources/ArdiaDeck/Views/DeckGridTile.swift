#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckGridTile: View {
  let tab: DeckTab
  let layout: DeckGridLayout
  let isSelected: Bool
  let isHidden: Bool
  var isCovered = false
  var isInteractive = true
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let morph: Namespace.ID?
  let actions: DeckCardActions
  let onSwipeClose: (CGFloat, CGFloat) -> Void

  @Environment(AppModel.self) private var app
  @Environment(\.colorScheme) private var scheme
  @Environment(\.displayScale) private var displayScale
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var swipe: CGFloat = 0
  @State private var faceFrame: CGRect = .zero
  @State private var threshold = HapticThreshold()

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: layout.corner, style: .continuous)
    let accent = RGBA(SpaceInk.accent(for: app.spaceLook, dark: scheme == .dark).glyph).color
    VStack(alignment: .leading, spacing: DeckGridLayout.belowHeader) {
      HStack(spacing: DeckHeaderLayout.iconSpacing) {
        Favicon(image: nil, pageURL: tab.url, isPrivate: tab.isPrivate, size: DeckHeaderLayout.icon)
        Text(tab.isPrivate ? DeckCopy.incognito : tab.displayTitle)
          .fixedFont(.deckCardHeader)
          .lineLimit(1)
      }
      .frame(height: DeckGridLayout.headerRow, alignment: .bottom)
      .padding(.horizontal, Spacing.hairline)
      .opacity(isHidden ? 0 : 1)
      .animation(reduceMotion ? nil : Motion.fade, value: isHidden)
      Button {
        actions.open(tab, faceFrame)
      } label: {
        face(accent: accent)
          .background {
            DeckCardShadow(corner: layout.corner, opacity: 0.12, radius: 14, offset: CGSize(width: 0, height: 4))
              .allowsHitTesting(false)
              .accessibilityHidden(true)
          }
          .modifier(DeckMorph(id: tab.id, namespace: morph))
          .opacity(isCovered ? 0 : 1)
          .overlay {
            if isInteractive {
              DeckCardInteractions(
                tab: tab,
                snapshot: snapshot,
                outline: DeckCardOutline(size: CGSize(width: layout.columnWidth, height: layout.faceHeight), corner: layout.corner),
                drag: .tile,
                actions: actions,
                face: { face(accent: accent) }
              )
            }
          }
          .contentShape(.interaction, shape)
      }
      .buttonStyle(.ardiaFilled)
      .overlay(alignment: .topTrailing) { closeButton }
      .opacity(isHidden ? 0 : 1)
      .onGeometryChange(for: CGRect.self) { proxy in proxy.frame(in: .global) } action: { faceFrame = $0 }
    }
    .offset(x: swipe)
    .opacity(DeckGridLayout.swipeOpacity(dx: swipe, width: layout.columnWidth))
    .transition(.asymmetric(insertion: .opacity, removal: departure))
    .gesture(DeckPanGesture(rule: .horizontal(activation: DeckGridLayout.swipeActivation)) { event in handleSwipe(event) })
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(tab.isPrivate ? DeckCopy.incognitoTab : tab.displayTitle)
    .accessibilityValue(tab.groupName.map { tab.host.isEmpty ? $0 : tab.host + ", " + $0 } ?? tab.host)
    .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
    .accessibilityAction { actions.open(tab, faceFrame) }
    .accessibilityAction(named: "Close Tab") { actions.close(tab) }
    .modifier(DeckPinAction(tab: tab, snapshot: snapshot, actions: actions))
  }

  private func face(accent: Color) -> some View {
    let shape = RoundedRectangle(cornerRadius: layout.corner, style: .continuous)
    return DeckCardFace(tab: tab, thumbnails: thumbnails, pixelWidth: Int(layout.columnWidth * displayScale))
      .frame(width: layout.columnWidth, height: layout.faceHeight)
      .clipShape(shape)
      .overlay(
        shape.strokeBorder(
          isSelected ? AnyShapeStyle(accent) : AnyShapeStyle(SemanticColor.text.color.opacity(0.08)),
          lineWidth: isSelected ? DeckGridLayout.selectedEdge : 0.5
        )
      )
      .overlay(alignment: .bottomLeading) {
        if let name = tab.groupName {
          DeckGroupBadge(name: name)
        }
      }
  }

  private var closeButton: some View {
    Button {
      actions.close(tab)
    } label: {
      Image(systemName: "xmark")
        .font(.system(size: DeckGridLayout.closeGlyph, weight: .medium))
        .foregroundStyle(SemanticColor.text.scheme.style)
        .frame(width: DeckGridLayout.closePlate, height: DeckGridLayout.closePlate)
        .clarityGlass(.regular.interactive(), in: .circle)
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .offset(x: -(layout.closeCenterInset - HitTarget.minimum / 2), y: layout.closeCenterInset - HitTarget.minimum / 2)
    .accessibilityLabel("Close Tab")
  }

  static func provider(for tab: DeckTab) -> NSItemProvider {
    let provider = NSItemProvider()
    if let url = tab.webURL, !tab.isPrivate {
      provider.registerObject(url as NSURL, visibility: .all)
    } else if let url = URL(string: "ardia-tab:" + tab.id) {
      provider.registerObject(url as NSURL, visibility: .ownProcess)
    }
    return provider
  }

  private var departure: AnyTransition {
    if reduceMotion { return .opacity }
    guard swipe != 0 else { return .opacity.combined(with: .scale(scale: 0.94)) }
    return .offset(x: DeckGridLayout.swipeDepartureOffset(dx: swipe, width: layout.columnWidth)).combined(with: .opacity)
  }

  private func handleSwipe(_ event: DeckPanEvent) {
    let dx = event.translation.width
    let velocity = event.velocity.width
    switch event.phase {
    case .began:
      app.haptics.begin(&threshold)
      swipe = dx
    case .changed:
      swipe = dx
      app.haptics.track(&threshold, armed: DeckGridLayout.swipeCloses(dx: dx, velocity: velocity, width: layout.columnWidth))
    case .ended:
      let closes = DeckGridLayout.swipeCloses(dx: dx, velocity: velocity, width: layout.columnWidth)
      app.haptics.end(&threshold, committed: closes)
      if closes {
        swipe = dx
        onSwipeClose(dx, velocity)
      } else {
        let release = reduceMotion ? Motion.fade : Motion.snap.animation(velocity: Double(velocity), over: Double(-dx))
        withAnimation(release) { swipe = 0 }
      }
    case .cancelled:
      app.haptics.end(&threshold, committed: false)
      withAnimation(Motion.snap.animation(reduceMotion: reduceMotion)) { swipe = 0 }
    }
  }
}
#endif
