#if os(iOS)
import SwiftUI
import UIKit

struct DeckPanGesture: UIGestureRecognizerRepresentable {
  var rule: DeckPanRule = .any
  var isEnabled = true
  var shouldBegin: (CGPoint) -> Bool = { _ in true }
  var onTouch: ((CGPoint?) -> Void)?
  var onTap: ((CGPoint) -> Void)?
  var onEvent: (DeckPanEvent) -> Void

  final class Coordinator: NSObject, UIGestureRecognizerDelegate {
    var rule: DeckPanRule = .any
    var shouldBegin: (CGPoint) -> Bool = { _ in true }
    var start: CGPoint = .zero

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
      guard let pan = gestureRecognizer as? UIPanGestureRecognizer, let view = pan.view else { return false }
      let translation = pan.translation(in: view)
      let location = pan.location(in: view)
      let origin = CGPoint(x: location.x - translation.x, y: location.y - translation.y)
      if case .horizontal = rule {
        let velocity = pan.velocity(in: view)
        guard abs(velocity.x) > abs(velocity.y) else { return false }
      }
      return shouldBegin(origin)
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
      false
    }
  }

  func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator {
    Coordinator()
  }

  func makeUIGestureRecognizer(context: Context) -> DeckPanRecognizer {
    let pan = DeckPanRecognizer()
    pan.maximumNumberOfTouches = 1
    pan.delegate = context.coordinator
    return pan
  }

  func updateUIGestureRecognizer(_ recognizer: DeckPanRecognizer, context: Context) {
    context.coordinator.rule = rule
    context.coordinator.shouldBegin = shouldBegin
    recognizer.isEnabled = isEnabled
    if let onTouch {
      let converter = context.converter
      recognizer.onTouch = { point in onTouch(point.map { converter.convert(globalPoint: $0) }) }
    } else {
      recognizer.onTouch = nil
    }
    if let onTap {
      let converter = context.converter
      recognizer.onTap = { point in onTap(converter.convert(globalPoint: point)) }
    } else {
      recognizer.onTap = nil
    }
  }

  func handleUIGestureRecognizerAction(_ recognizer: DeckPanRecognizer, context: Context) {
    let location = context.converter.localLocation
    let translation = context.converter.localTranslation ?? .zero
    let velocity = context.converter.localVelocity ?? .zero
    let phase: DeckPanPhase
    switch recognizer.state {
    case .began:
      context.coordinator.start = CGPoint(x: location.x - translation.x, y: location.y - translation.y)
      phase = .began
    case .changed:
      phase = .changed
    case .ended:
      phase = .ended
    case .cancelled, .failed:
      phase = .cancelled
    default:
      return
    }
    onEvent(DeckPanEvent(
      phase: phase,
      start: context.coordinator.start,
      translation: CGSize(width: translation.x, height: translation.y),
      velocity: CGSize(width: velocity.x, height: velocity.y)
    ))
  }
}

final class DeckPanRecognizer: UIPanGestureRecognizer {
  var onTouch: ((CGPoint?) -> Void)?
  var onTap: ((CGPoint) -> Void)?

  override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
    super.touchesBegan(touches, with: event)
    guard let touch = touches.first, numberOfTouches <= 1 else {
      onTouch?(nil)
      return
    }
    onTouch?(touch.location(in: nil))
  }

  override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
    let tapLocation = state == .possible && numberOfTouches <= 1 ? touches.first?.location(in: nil) : nil
    super.touchesEnded(touches, with: event)
    onTouch?(nil)
    if let tapLocation {
      onTap?(tapLocation)
    }
  }

  override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
    super.touchesCancelled(touches, with: event)
    onTouch?(nil)
  }

  override func reset() {
    super.reset()
    onTouch?(nil)
  }
}
#endif
