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
}

struct DeckCardView: View {
  let tab: DeckTab
  let placement: DeckCardPlacement
  let size: CGSize
  let corner: CGFloat
  let isSelected: Bool
  let isHidden: Bool
  let isPressed: Bool
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let morph: Namespace.ID?
  let actions: DeckCardActions

  var body: some View {
    ZStack(alignment: .topLeading) {
      DeckCardHeader(tab: tab, layout: placement.header) { actions.close(tab) }
        .offset(
          x: placement.header.left - (placement.frame.midX - size.width / 2),
          y: placement.frame.minY - (placement.frame.midY - size.height / 2) - DeckGeometry.headerGap - DeckHeaderLayout.height
        )
        .opacity(placement.headerOpacity)
      DeckCardContent(
        tab: tab,
        size: size,
        corner: corner,
        isPressed: isPressed,
        thumbnails: thumbnails,
        snapshot: snapshot,
        morph: morph,
        actions: actions
      )
      .equatable()
      .scaleEffect(placement.scale, anchor: .center)
      .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: corner, style: .continuous).scale(placement.scale))
      .contextMenu {
        DeckCardMenu(
          tab: tab,
          snapshot: snapshot,
          onCopy: { actions.copy(tab) },
          onPin: { actions.pin(tab) },
          onMove: { space in actions.move(tab, space) },
          onGroup: { command in actions.group(tab, command) },
          onClose: { actions.close(tab) }
        )
      }
    }
    .frame(width: size.width, height: size.height, alignment: .topLeading)
    .position(x: placement.frame.midX, y: placement.frame.midY)
    .opacity(isHidden ? 0 : 1)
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
  let isPressed: Bool
  let thumbnails: TabThumbnails
  let snapshot: DeckSnapshot
  let morph: Namespace.ID?
  let actions: DeckCardActions

  @Environment(\.displayScale) private var displayScale

  nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
    lhs.tab == rhs.tab && lhs.size == rhs.size && lhs.corner == rhs.corner && lhs.isPressed == rhs.isPressed
      && lhs.thumbnails === rhs.thumbnails && lhs.snapshot == rhs.snapshot && lhs.morph == rhs.morph && lhs.actions === rhs.actions
  }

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
      .background {
        DeckCardShadow(corner: corner)
          .allowsHitTesting(false)
          .accessibilityHidden(true)
      }
      .modifier(DeckMorph(id: tab.id, namespace: morph))
      .contentShape(.dragPreview, shape)
      .modifier(DeckLinkDrag(tab: tab, actions: actions))
      .pressEffect(.filled, isPressed: isPressed)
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

struct DeckLinkDrag: ViewModifier {
  let tab: DeckTab
  let actions: DeckCardActions

  func body(content: Content) -> some View {
    if let url = tab.webURL, !tab.isPrivate {
      content.onDrag {
        actions.beginDrag(tab)
        return NSItemProvider(object: url as NSURL)
      }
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
}

struct DeckGroupBadge: View {
  let name: String

  var body: some View {
    Label(name, systemImage: "rectangle.stack")
      .font(.caption2.weight(.semibold))
      .labelStyle(.titleAndIcon)
      .lineLimit(1)
      .padding(.horizontal, Spacing.tight)
      .padding(.vertical, Spacing.hairline)
      .foregroundStyle(.primary)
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
      .font(.caption2.weight(.semibold))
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
