#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckCardPlacement: Hashable {
  let frame: CGRect
  let scale: CGFloat
  let header: DeckHeaderLayout
  let headerOpacity: CGFloat
  let zIndex: Double
  var visibleWidth: CGFloat?
  var dim: CGFloat = 0
  let headerBottom: CGFloat
  var headerScale: CGFloat = 1
  var pressFade: CGFloat = 1

  static let reducedPressFade = 1 - PressKind.filled.visual(pressed: true, reduceMotion: true).opacity
}

struct DeckCardView: View {
  let tab: DeckTab
  let placement: DeckCardPlacement
  let size: CGSize
  let corner: CGFloat
  let isSelected: Bool
  let isHidden: Bool
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let morph: Namespace.ID?
  let actions: DeckCardActions
  var isInteractive = false

  var body: some View {
    ZStack(alignment: .topLeading) {
      DeckCardHeader(tab: tab, layout: placement.header) { actions.close(tab) }
        .scaleEffect(placement.headerScale, anchor: .bottomLeading)
        .offset(
          x: placement.header.left - (placement.frame.midX - size.width / 2),
          y: placement.headerBottom - (placement.frame.midY - size.height / 2) - DeckHeaderLayout.height
        )
        .opacity(placement.headerOpacity)
      DeckCardContent(
        tab: tab,
        size: size,
        corner: corner,
        thumbnails: thumbnails,
        snapshot: snapshot,
        morph: morph,
        actions: actions
      )
      .equatable()
      .overlay {
        if placement.dim > 0 {
          RoundedRectangle(cornerRadius: corner, style: .continuous)
            .fill(.black.opacity(placement.dim))
            .allowsHitTesting(false)
        }
      }
      .scaleEffect(placement.scale, anchor: .center)
      .opacity(isHidden ? 0 : placement.pressFade)
      if isInteractive {
        DeckCardInteractions(
          tab: tab,
          snapshot: snapshot,
          outline: DeckCardOutline(
            size: size,
            scale: placement.scale,
            corner: corner,
            visibleWidth: placement.visibleWidth,
            dim: placement.dim
          ),
          drag: .link,
          actions: actions,
          face: { DeckCardBody(tab: tab, size: size, corner: corner, thumbnails: thumbnails) }
        )
        .frame(width: size.width, height: size.height)
      }
    }
    .frame(width: size.width, height: size.height, alignment: .topLeading)
    .position(x: placement.frame.midX, y: placement.frame.midY)
    .zIndex(placement.zIndex)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(tab.isPrivate ? DeckCopy.incognitoTab : tab.displayTitle)
    .accessibilityValue(tab.groupName.map { tab.host.isEmpty ? $0 : tab.host + ", " + $0 } ?? tab.host)
    .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
    .accessibilityAction { actions.open(tab, placement.frame) }
    .accessibilityAction(named: "Close Tab") { actions.close(tab) }
    .modifier(DeckPinAction(tab: tab, snapshot: snapshot, actions: actions))
  }
}

struct DeckCardContent: View, Equatable {
  let tab: DeckTab
  let size: CGSize
  let corner: CGFloat
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let morph: Namespace.ID?
  let actions: DeckCardActions

  nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
    lhs.tab == rhs.tab && lhs.size == rhs.size && lhs.corner == rhs.corner
      && lhs.thumbnails === rhs.thumbnails && lhs.snapshot == rhs.snapshot && lhs.morph == rhs.morph && lhs.actions === rhs.actions
  }

  var body: some View {
    DeckCardBody(tab: tab, size: size, corner: corner, thumbnails: thumbnails)
      .background {
        DeckCardShadow(corner: corner)
          .allowsHitTesting(false)
          .accessibilityHidden(true)
      }
      .modifier(DeckMorph(id: tab.id, namespace: morph))
  }
}

struct DeckCardBody: View {
  let tab: DeckTab
  let size: CGSize
  let corner: CGFloat
  let thumbnails: TabThumbnails

  @Environment(\.displayScale) private var displayScale

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: corner, style: .continuous)
    DeckCardFace(tab: tab, thumbnails: thumbnails, pixelWidth: Int(size.width * displayScale))
      .frame(width: size.width, height: size.height)
      .clipShape(shape)
      .overlay(shape.strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.5))
      .overlay(alignment: .topLeading) {
        if let device = tab.receivedFrom {
          ReceivedBadge(device: device)
        }
      }
      .overlay(alignment: .bottomLeading) {
        if let name = tab.groupName {
          DeckGroupBadge(name: name)
        }
      }
  }
}

struct DeckMorph: ViewModifier {
  let id: String
  let namespace: Namespace.ID?

  func body(content: Content) -> some View {
    if let namespace {
      content.matchedGeometryEffect(id: id, in: namespace)
    } else {
      content
    }
  }
}

struct DeckPinAction: ViewModifier {
  let tab: DeckTab
  let snapshot: DeckSnapshot
  let actions: DeckCardActions

  func body(content: Content) -> some View {
    if snapshot.syncOn, !tab.isPrivate, tab.webURL != nil {
      content.accessibilityAction(named: tab.isPinned ? "Unpin from Mac" : "Pin to Mac") { actions.pin(tab) }
    } else {
      content
    }
  }
}

@MainActor
final class DeckCardActions {
  var open: (DeckTab, CGRect) -> Void = { _, _ in }
  var close: (DeckTab) -> Void = { _ in }
  var copy: (DeckTab) -> Void = { _ in }
  var pin: (DeckTab) -> Void = { _ in }
  var move: (DeckTab, DeckSpace) -> Void = { _, _ in }
  var group: (DeckTab, DeckGroupCommand) -> Void = { _, _ in }
  var beginDrag: (DeckTab) -> Void = { _ in }
  var dragStarted: () -> Void = {}
  var dragEnded: (Bool) -> Void = { _ in }
  var menu: (DeckTab, DeckCardMenuPhase) -> Void = { _, _ in }
  private var menuTab: DeckTab?
  private var menuEnding = false

  var isMenuUp: Bool { menuTab != nil }

  func menuShows(_ tab: DeckTab) {
    if let shown = menuTab, shown.id != tab.id { menu(shown, .ended) }
    menuTab = tab
    menuEnding = false
    menu(tab, .shown)
  }

  func menuLifted(_ tab: DeckTab) {
    guard menuTab?.id == tab.id, !menuEnding else { return }
    menu(tab, .lifted)
  }

  func menuEnds(_ tab: DeckTab) {
    guard menuTab?.id == tab.id else { return }
    menuEnding = true
    menu(tab, .ending)
  }

  func menuEnded(_ tab: DeckTab) {
    guard menuTab?.id == tab.id else { return }
    menuTab = nil
    menuEnding = false
    menu(tab, .ended)
  }
}

struct DeckGroupBadge: View {
  let name: String

  var body: some View {
    Label(name, systemImage: "rectangle.stack")
      .textRole(.badge)
      .labelStyle(.titleAndIcon)
      .lineLimit(1)
      .padding(.horizontal, Spacing.tight)
      .padding(.vertical, Spacing.hairline)
      .foregroundStyle(SemanticColor.text.scheme.style)
      .background(.regularMaterial, in: .capsule)
      .padding(10)
      .accessibilityHidden(true)
  }
}

struct ReceivedBadge: View {
  let device: String

  @Environment(\.colorScheme) private var scheme
  @Environment(AppModel.self) private var app

  var body: some View {
    Label("From Your Mac", systemImage: "laptopcomputer")
      .textRole(.badge)
      .labelStyle(.titleAndIcon)
      .padding(.horizontal, Spacing.tight)
      .padding(.vertical, Spacing.hairline)
      .foregroundStyle(RGBA(SpaceInk.accent(for: app.spaceLook, dark: scheme == .dark).onFill).color)
      .background(RGBA(SpaceInk.accent(for: app.spaceLook, dark: scheme == .dark).fill).color, in: .capsule)
      .padding(10)
      .accessibilityLabel("From \(device)")
  }
}
#endif
