#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

struct PageStrip<Slot: View>: View {
  let pager: BarPager
  let line: [CoreTab]
  let index: Int
  let corner: CGFloat
  @ViewBuilder let slot: (CoreTab, Bool) -> Slot
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    ZStack {
      ForEach(slots, id: \.tab.id) { entry in
        slot(entry.tab, entry.step == 0)
          .modifier(StripPlacement(pager: pager, step: entry.step, corner: corner, reduceMotion: reduceMotion))
      }
    }
  }

  private var slots: [Entry] {
    guard line.indices.contains(index) else { return [] }
    return pager.visible.compactMap { step in
      let position = index + step
      return line.indices.contains(position) ? Entry(step: step, tab: line[position]) : nil
    }
  }

  private struct Entry {
    let step: Int
    let tab: CoreTab
  }
}

private struct StripPlacement: ViewModifier {
  static let edgeShadow: CGFloat = 0.26
  static let edgeShadowRadius: CGFloat = 18

  let pager: BarPager
  let step: Int
  let corner: CGFloat
  let reduceMotion: Bool

  func body(content: Content) -> some View {
    let moving = pager.isMoving || pager.isHeld
    let pose = PagerPose.pose(
      step: step, origin: moving ? pager.origin : 0, offset: pager.value, stride: pager.stride,
      before: pager.before, after: pager.after, reduceMotion: reduceMotion
    )
    let shape = RoundedRectangle(cornerRadius: moving ? corner : 0, style: .continuous)
    content
      .overlay { Color.black.opacity(pose.dim).allowsHitTesting(false) }
      .clipShape(shape)
      .background {
        if pose.shadow > 0 {
          shape.fill(.black).shadow(color: .black.opacity(Self.edgeShadow * pose.shadow), radius: Self.edgeShadowRadius)
        }
      }
      .scaleEffect(pose.scale)
      .offset(x: pose.x)
      .zIndex(pose.onTop ? 1 : 0)
      .allowsHitTesting(!moving && step == 0)
      .accessibilityHidden(step != 0)
  }
}

struct PageSlot: View {
  let core: CoreTab
  let tab: WebTab?
  let isCurrent: Bool
  let snapshots: any TabSnapshotProviding
  let topInset: CGFloat
  let bottomInset: CGFloat
  let heldInsets: EdgeInsets?

  var body: some View {
    let painted = tab?.state.hasPainted ?? false
    let snapshot = painted && tab?.state.isOnScreen == true ? nil : snapshots.snapshot(for: core.id)
    ZStack {
      if let tab, tab.webView != nil {
        WebPageView(tab: tab, topInset: topInset, bottomInset: bottomInset, heldInsets: heldInsets)
          .id(tab.state.isLoaded ? "loaded" : "unloaded")
          .allowsHitTesting(snapshot == nil)
          .accessibilityHidden(snapshot != nil)
      }
      if tab?.state.isFloatingVideo == true {
        SnapshotFace(core: core, image: snapshots.snapshot(for: core.id))
      } else if !painted {
        if isCurrent, let tab {
          PagePlaceholder(page: tab.state, snapshot: snapshot)
            .transition(snapshot == nil
              ? AnyTransition.asymmetric(insertion: .identity, removal: .opacity.animation(Motion.fade))
              : .identity)
        } else {
          SnapshotFace(core: core, image: snapshot)
        }
      } else if tab?.state.isOnScreen == false {
        if !isCurrent || snapshot != nil {
          SnapshotFace(core: core, image: snapshot)
            .transition(.identity)
        }
      }
    }
  }
}

private struct SnapshotFace: View {
  let core: CoreTab
  let image: Image?

  var body: some View {
    ZStack {
      ColorRoles.canvasSurface.color
      if let image {
        image.resizable().aspectRatio(contentMode: .fill).frame(maxHeight: .infinity, alignment: .top)
      }
    }
    .allowsHitTesting(false)
  }
}
#endif
