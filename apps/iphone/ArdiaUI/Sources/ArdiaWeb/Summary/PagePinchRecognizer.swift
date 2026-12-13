#if canImport(UIKit)
import UIKit

final class PagePinchRecognizer: UIPinchGestureRecognizer, UIGestureRecognizerDelegate {
  struct Hold {
    var scale: Double
    var shift: CGPoint
  }

  var moment: (() -> PagePinch.Moment?)?
  var mayBegin: (() -> Bool)?
  var onTaken: (() -> Void)?
  var onHeld: ((Hold) -> Void)?
  var onLetGo: ((_ fired: Bool) -> Void)?
  weak var zoomer: UIScrollView?

  private var pinch: PagePinch?
  private var start = CGPoint.zero
  private var taken = false
  private var engaged = false
  private weak var heldZoomer: UIScrollView?
  private var heldZoomerBounced = true
  private var feedback: UIImpactFeedbackGenerator?

  static func make() -> PagePinchRecognizer {
    let recognizer = PagePinchRecognizer(target: nil, action: nil)
    recognizer.addTarget(recognizer, action: #selector(pinched))
    recognizer.delegate = recognizer
    recognizer.cancelsTouchesInView = false
    recognizer.delaysTouchesBegan = false
    recognizer.delaysTouchesEnded = false
    return recognizer
  }

  var isHolding: Bool { taken }

  func cancelHold() {
    let wasTaken = taken
    pinch = nil
    taken = false
    engaged = false
    freeZoomer()
    if state == .began || state == .changed {
      isEnabled = false
      isEnabled = true
    }
    if wasTaken { onLetGo?(false) }
  }

  func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
    true
  }

  func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
    guard gestureRecognizer === self, mayBegin?() != false, let moment = moment?() else { return false }
    pinch = PagePinch(at: moment, scale: Double(scale))
    taken = false
    engaged = false
    guard pinch != nil else { return false }
    start = location(in: view)
    if feedback == nil, let view { feedback = UIImpactFeedbackGenerator(style: .soft, view: view) }
    feedback?.prepare()
    return true
  }

  private func take() {
    taken = true
    if let zoomer {
      heldZoomer = zoomer
      heldZoomerBounced = zoomer.bouncesZoom
      zoomer.bouncesZoom = false
    }
    holdZoomerAtMinimum()
    onTaken?()
  }

  private func holdZoomerAtMinimum() {
    guard let zoomer = heldZoomer, zoomer.zoomScale != zoomer.minimumZoomScale else { return }
    zoomer.setZoomScale(zoomer.minimumZoomScale, animated: false)
  }

  private func freeZoomer() {
    heldZoomer?.bouncesZoom = heldZoomerBounced
    heldZoomer = nil
  }

  @objc private func pinched() {
    let current = Double(scale)
    switch state {
    case .changed:
      guard var pinch, numberOfTouches >= 2 else { return }
      pinch.moved(to: current)
      self.pinch = pinch
      if pinch.wentOutward {
        if taken { cancelHold() }
        return
      }
      if !taken, current < 1 { take() }
      guard taken else { return }
      holdZoomerAtMinimum()
      let nowEngaged = PagePinch.isEngaged(at: current)
      if nowEngaged != engaged {
        engaged = nowEngaged
        feedback?.impactOccurred(intensity: nowEngaged ? 0.6 : 0.3)
      }
      let at = location(in: view)
      onHeld?(Hold(scale: current, shift: CGPoint(x: at.x - start.x, y: at.y - start.y)))
    case .ended, .cancelled, .failed:
      guard var pinch else { return }
      let wasTaken = taken
      self.pinch = nil
      taken = false
      engaged = false
      freeZoomer()
      pinch.moved(to: current)
      let ending: PagePinch.Ending = state == .ended ? .ended : state == .cancelled ? .cancelled : .failed
      let fired = wasTaken && (moment?()).map { pinch.fires(ending, velocity: Double(velocity), at: $0) } == true
      if fired { feedback?.impactOccurred(intensity: 0.5) }
      if wasTaken { onLetGo?(fired) }
    default:
      break
    }
  }
}
#endif
