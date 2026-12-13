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

  var body: some View {
    ZStack {
      ForEach(slots, id: \.tab.id) { entry in
        slot(entry.tab, entry.step == 0)
          .modifier(StripPlacement(pager: pager, step: entry.step, corner: corner))
          .zIndex(entry.step == 0 ? 1 : 0)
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
  let pager: BarPager
  let step: Int
  let corner: CGFloat

  func body(content: Content) -> some View {
    let moving = pager.isMoving || pager.isHeld
    content
      .clipShape(.rect(cornerRadius: moving ? corner : 0, style: .continuous))
      .offset(x: pager.value + CGFloat(step) * pager.stride)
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

  var body: some View {
    let painted = tab?.state.hasPainted ?? false
    ZStack {
      if let tab, tab.webView != nil {
        WebPageView(tab: tab, topInset: topInset, bottomInset: bottomInset)
          .id(tab.state.isLoaded ? "loaded" : "unloaded")
      }
      if !painted {
        if isCurrent, let tab {
          PagePlaceholder(page: tab.state, snapshot: snapshots.snapshot(for: core.id))
            .transition(.asymmetric(insertion: .identity, removal: .opacity.animation(Motion.fade)))
        } else {
          SnapshotFace(core: core, image: snapshots.snapshot(for: core.id))
        }
      } else if tab?.state.isOnScreen == false, let image = snapshots.snapshot(for: core.id) {
        SnapshotFace(core: core, image: image)
          .transition(.asymmetric(insertion: .identity, removal: .opacity.animation(Motion.fade)))
      }
    }
  }
}

private struct SnapshotFace: View {
  let core: CoreTab
  let image: Image?

  var body: some View {
    ZStack {
      Color(uiColor: .systemBackground)
      if let image {
        image.resizable().aspectRatio(contentMode: .fill).frame(maxHeight: .infinity, alignment: .top)
      } else {
        Favicon(image: nil, pageURL: core.url, size: FaviconSize.placeholder)
      }
    }
  }
}
#endif
