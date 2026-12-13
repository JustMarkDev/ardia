#if canImport(UIKit) && canImport(WebKit)
import ArdiaDesign
import UIKit
import WebKit

final class PastHistorySwipe: NSObject, UIGestureRecognizerDelegate {
  private weak var tab: WebTab?
  private weak var view: WKWebView?
  private let recognizer = UIScreenEdgePanGestureRecognizer()
  private let catcher = UIPanGestureRecognizer()
  private let shade = UIView()
  private var threshold = HapticThreshold()
  private var settle: UIViewPropertyAnimator?
  private var start: CGFloat = 0
  private var slop: CGFloat = 0

  init(tab: WebTab, view: WKWebView) {
    self.tab = tab
    self.view = view
    super.init()
    recognizer.edges = .left
    recognizer.delegate = self
    recognizer.addTarget(self, action: #selector(moved(_:)))
    view.addGestureRecognizer(recognizer)
    catcher.maximumNumberOfTouches = 1
    catcher.isEnabled = false
    catcher.delegate = self
    catcher.addTarget(self, action: #selector(moved(_:)))
    view.addGestureRecognizer(catcher)
    shade.backgroundColor = .black
    shade.isUserInteractionEnabled = false
  }

  func detach() {
    settle?.stopAnimation(true)
    settle = nil
    view?.removeGestureRecognizer(recognizer)
    view?.removeGestureRecognizer(catcher)
    shade.removeFromSuperview()
  }

  func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
    guard let view, let pan = gestureRecognizer as? UIPanGestureRecognizer else { return false }
    let travel = pan.translation(in: view)
    if pan === catcher { return abs(travel.x) > abs(travel.y) }
    guard let tab, !view.canGoBack, tab.state.failure == nil || !tab.state.canGoBack else { return false }
    let point = pan.location(in: view)
    return PastHistorySwipeRules.startsAtEdge(x: Double(point.x - travel.x))
      && PastHistorySwipeRules.decide(dx: Double(travel.x), dy: Double(travel.y)) != .refuse
  }

  func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
    false
  }

  @objc private func moved(_ pan: UIPanGestureRecognizer) {
    guard let view, let container = view.superview else { return }
    let width = Double(container.bounds.width)
    let raw = Double(pan.translation(in: container).x)
    switch pan.state {
    case .began:
      begin(view: view, container: container)
      slop = CGFloat(raw)
      track(view: view, distance: Double(start), width: width)
    case .changed:
      track(view: view, distance: max(Double(start) + raw - Double(slop), 0), width: width)
    case .ended, .cancelled, .failed:
      let distance = max(Double(start) + raw - Double(slop), 0)
      let velocity = Double(pan.velocity(in: container).x)
      let commits = pan.state == .ended && PastHistorySwipeRules.commits(distance: distance, velocity: velocity, wasArmed: threshold.isArmed)
      tab?.session?.haptics?.end(&threshold, committed: commits)
      finish(commits: commits, width: CGFloat(width), velocity: velocity, distance: distance)
    default:
      break
    }
  }

  private func begin(view: WKWebView, container: UIView) {
    if let settle, settle.state == .active {
      settle.stopAnimation(true)
      self.settle = nil
      start = view.transform.tx
    } else {
      start = 0
      shade.frame = container.bounds
      shade.alpha = 0
      container.insertSubview(shade, belowSubview: view)
    }
    catcher.isEnabled = false
    view.alpha = 1
    view.layer.shadowColor = UIColor.black.cgColor
    view.layer.shadowOpacity = 0.18
    view.layer.shadowRadius = 12
    view.layer.shadowPath = UIBezierPath(rect: view.bounds).cgPath
    if let haptics = tab?.session?.haptics {
      haptics.begin(&threshold)
      haptics.track(&threshold, armed: PastHistorySwipeRules.isArmed(distance: Double(start), wasArmed: false))
    }
  }

  private func track(view: WKWebView, distance: Double, width: Double) {
    tab?.session?.haptics?.track(&threshold, armed: PastHistorySwipeRules.isArmed(distance: distance, wasArmed: threshold.isArmed))
    view.transform = CGAffineTransform(translationX: distance, y: 0)
    shade.alpha = CGFloat(PastHistorySwipeRules.shade * (1 - PastHistorySwipeRules.progress(distance: distance, width: width)))
  }

  private func finish(commits: Bool, width: CGFloat, velocity: Double, distance: Double) {
    guard let view else { return }
    let reduced = UIAccessibility.isReduceMotionEnabled
    let target = Double(commits ? width : 0)
    let carried = Motion.handoff.landingVelocity(velocity, from: distance, to: target)
    let relative = Motion.relativeVelocity(carried, over: target - distance)
    let timing = UISpringTimingParameters(duration: Motion.handoff.response, bounce: 0, initialVelocity: CGVector(dx: relative, dy: 0))
    let animator = reduced && commits
      ? UIViewPropertyAnimator(duration: Motion.fadeDuration, curve: .easeOut)
      : UIViewPropertyAnimator(duration: Motion.handoff.response, timingParameters: timing)
    animator.addAnimations { [weak self] in
      if reduced && commits {
        view.alpha = 0
      } else {
        view.transform = commits ? CGAffineTransform(translationX: width, y: 0) : .identity
      }
      self?.shade.alpha = 0
    }
    animator.addCompletion { [weak self, weak view] position in
      guard position == .end else { return }
      self?.catcher.isEnabled = false
      self?.settle = nil
      self?.shade.removeFromSuperview()
      view?.layer.shadowOpacity = 0
      view?.layer.shadowPath = nil
      if commits {
        self?.tab?.closeFromSwipe()
      }
      view?.transform = .identity
      view?.alpha = 1
    }
    settle = animator
    catcher.isEnabled = !commits
    animator.startAnimation()
  }
}
#endif
