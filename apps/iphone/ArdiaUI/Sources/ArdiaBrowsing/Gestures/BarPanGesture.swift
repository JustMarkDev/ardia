#if canImport(UIKit)
import SwiftUI
import UIKit

enum BarPanEvent {
  case touched
  case began(BarGestureKind)
  case changed(translation: CGSize, velocity: CGSize)
  case ended(translation: CGSize, velocity: CGSize)
  case cancelled
  case lifted
}

struct BarPanGesture: UIGestureRecognizerRepresentable {
  var intent: (CGSize) -> BarGestureKind
  var onEvent: (BarPanEvent) -> Void

  final class Coordinator: NSObject, UIGestureRecognizerDelegate {
    var intent: (CGSize) -> BarGestureKind = { _ in .none }
    var onEvent: (BarPanEvent) -> Void = { _ in }
    var kind: BarGestureKind = .none
    var slop: CGPoint = .zero

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
      guard let pan = gestureRecognizer as? UIPanGestureRecognizer else { return false }
      let moved = pan.translation(in: nil)
      kind = intent(CGSize(width: moved.x, height: moved.y))
      return kind != .none
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
      false
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
      other.view is UIScrollView && other is UIPanGestureRecognizer
    }
  }

  func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator {
    Coordinator()
  }

  func makeUIGestureRecognizer(context: Context) -> BarPanRecognizer {
    let pan = BarPanRecognizer()
    pan.maximumNumberOfTouches = 1
    pan.delegate = context.coordinator
    let coordinator = context.coordinator
    pan.onTouch = { [weak coordinator] in coordinator?.onEvent(.touched) }
    pan.onLift = { [weak coordinator] in coordinator?.onEvent(.lifted) }
    return pan
  }

  func updateUIGestureRecognizer(_ recognizer: BarPanRecognizer, context: Context) {
    context.coordinator.intent = intent
    context.coordinator.onEvent = onEvent
  }

  func handleUIGestureRecognizerAction(_ recognizer: BarPanRecognizer, context: Context) {
    let coordinator = context.coordinator
    let raw = recognizer.translation(in: nil)
    let speed = recognizer.velocity(in: nil)
    let velocity = CGSize(width: speed.x, height: speed.y)
    switch recognizer.state {
    case .began:
      recognizer.didRecognize = true
      coordinator.slop = BarPanGesture.slop(raw)
      onEvent(.began(coordinator.kind))
      onEvent(.changed(translation: travel(raw, slop: coordinator.slop), velocity: velocity))
    case .changed:
      onEvent(.changed(translation: travel(raw, slop: coordinator.slop), velocity: velocity))
    case .ended:
      onEvent(.ended(translation: travel(raw, slop: coordinator.slop), velocity: velocity))
    case .cancelled, .failed:
      onEvent(.cancelled)
    default:
      break
    }
  }

  static let slopLimit: CGFloat = 12

  static func slop(_ raw: CGPoint) -> CGPoint {
    CGPoint(x: min(max(raw.x, -slopLimit), slopLimit), y: min(max(raw.y, -slopLimit), slopLimit))
  }

  private func travel(_ raw: CGPoint, slop: CGPoint) -> CGSize {
    CGSize(width: raw.x - slop.x, height: raw.y - slop.y)
  }
}

final class BarPanRecognizer: UIPanGestureRecognizer {
  var onTouch: (() -> Void)?
  var onLift: (() -> Void)?
  var didRecognize = false
  private var touching = false

  override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
    super.touchesBegan(touches, with: event)
    guard !touching else { return }
    touching = true
    onTouch?()
  }

  override func reset() {
    super.reset()
    if touching, !didRecognize { onLift?() }
    touching = false
    didRecognize = false
  }
}
#endif
