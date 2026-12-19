#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI
import UIKit

struct LibraryPager<Page: View>: View {
  @Binding var section: LibrarySection
  @ViewBuilder var page: (LibrarySection) -> Page

  @Environment(\.layoutDirection) private var layoutDirection
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.haptics) private var haptics
  @State private var width: CGFloat = 0
  @State private var travel: CGFloat = 0

  private var sections: [LibrarySection] { LibrarySection.allCases }
  private var index: Int { sections.firstIndex(of: section) ?? 0 }
  private var rightToLeft: Bool { layoutDirection == .rightToLeft }

  var body: some View {
    let share = LibraryPaging.position(index: index, count: sections.count, travel: Double(travel), width: Double(width)) / Double(sections.count)
    Color.clear
      .overlay(alignment: .leading) {
        HStack(spacing: 0) {
          ForEach(sections, id: \.self) { item in
            page(item)
              .containerRelativeFrame(.horizontal)
              .accessibilityHidden(item != section)
              .allowsHitTesting(item == section)
          }
        }
        .alignmentGuide(.leading) { stack in stack.width * share }
      }
      .mask { Rectangle().ignoresSafeArea(edges: .vertical) }
      .onGeometryChange(for: CGFloat.self) { proxy in
        proxy.size.width
      } action: { newWidth in
        width = newWidth
      }
      .gesture(LibraryPagePan(canBegin: canBegin, onEvent: handle))
  }

  private func canBegin(_ horizontal: CGFloat) -> Bool {
    LibraryPaging.canBegin(index: index, count: sections.count, forward: LibraryPaging.forward(Double(horizontal), rightToLeft: rightToLeft))
  }

  private func handle(_ event: LibraryPagePanEvent) {
    switch event {
    case .changed(let translation):
      travel = CGFloat(LibraryPaging.forward(Double(translation), rightToLeft: rightToLeft))
    case .ended(let translation, let velocity):
      let moved = LibraryPaging.forward(Double(translation), rightToLeft: rightToLeft)
      let speed = LibraryPaging.forward(Double(velocity), rightToLeft: rightToLeft)
      settle(to: LibraryPaging.settle(index: index, count: sections.count, travel: moved, velocity: speed, width: Double(width)), from: moved, speed: speed)
    case .cancelled:
      settle(to: index, from: Double(travel), speed: 0)
    }
  }

  private func settle(to target: Int, from moved: Double, speed: Double) {
    let remaining = Double(target - index) * Double(width) - moved
    let animation = reduceMotion ? Motion.fade : Motion.layout.animation(velocity: speed, over: remaining)
    if target != index { _ = haptics?.play(.selection) }
    withAnimation(animation) {
      travel = 0
      if sections.indices.contains(target) { section = sections[target] }
    }
  }
}

enum LibraryPagePanEvent {
  case changed(translation: CGFloat)
  case ended(translation: CGFloat, velocity: CGFloat)
  case cancelled
}

struct LibraryPagePan: UIGestureRecognizerRepresentable {
  var canBegin: (CGFloat) -> Bool
  var onEvent: (LibraryPagePanEvent) -> Void

  final class Coordinator: NSObject, UIGestureRecognizerDelegate {
    var canBegin: (CGFloat) -> Bool = { _ in false }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
      guard let pan = gestureRecognizer as? UIPanGestureRecognizer else { return false }
      let velocity = pan.velocity(in: pan.view)
      guard abs(velocity.x) > abs(velocity.y) else { return false }
      return canBegin(velocity.x)
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
      false
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRequireFailureOf other: UIGestureRecognizer) -> Bool {
      guard other is UIPanGestureRecognizer, let list = other.view as? UIScrollView else { return false }
      return other !== list.panGestureRecognizer
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
      guard let list = other.view as? UIScrollView else { return false }
      return other === list.panGestureRecognizer
    }
  }

  func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator {
    Coordinator()
  }

  func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
    let pan = UIPanGestureRecognizer()
    pan.maximumNumberOfTouches = 1
    pan.delegate = context.coordinator
    return pan
  }

  func updateUIGestureRecognizer(_ recognizer: UIPanGestureRecognizer, context: Context) {
    context.coordinator.canBegin = canBegin
  }

  func handleUIGestureRecognizerAction(_ recognizer: UIPanGestureRecognizer, context: Context) {
    let translation = recognizer.translation(in: recognizer.view).x
    switch recognizer.state {
    case .began, .changed:
      onEvent(.changed(translation: translation))
    case .ended:
      onEvent(.ended(translation: translation, velocity: recognizer.velocity(in: recognizer.view).x))
    case .cancelled, .failed:
      onEvent(.cancelled)
    default:
      break
    }
  }
}
#endif
