import ArdiaDesign
import SwiftUI
import UIKit

@MainActor
final class StageBackdrop {
  private let view = UIVisualEffectView(effect: nil)
  private var animator: UIViewPropertyAnimator?
  private(set) var isShown = false
  private var material: UIBlurEffect.Style = .systemThinMaterial

  init() {
    view.isUserInteractionEnabled = false
    view.accessibilityElementsHidden = true
    view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
  }

  var isAttached: Bool { view.window != nil && pending == nil }

  func attach(to host: UIView, style: UIUserInterfaceStyle) {
    view.overrideUserInterfaceStyle = style
    if view.superview !== host {
      view.removeFromSuperview()
      view.frame = host.bounds
      host.insertSubview(view, at: 0)
    }
    if isShown, animator == nil, view.window != nil, let pending { run(pending) }
  }

  private var pending: (spring: Spring, reduced: Bool)?

  func show(_ shown: Bool, on spring: Spring, reduced: Bool, clarity: Double) {
    let next = Self.material(clarity: clarity)
    if shown, next != material {
      material = next
      if let animator, animator.state == .active {
        let progress = animator.fractionComplete
        animator.stopAnimation(true)
        view.effect = nil
        isShown = true
        run((spring, reduced), progress: progress)
        return
      }
    }
    guard shown != isShown else { return }
    isShown = shown
    if let animator, animator.state == .active {
      animator.pauseAnimation()
      animator.isReversed = !shown
      animator.startAnimation()
      return
    }
    guard shown else {
      pending = nil
      view.effect = nil
      return
    }
    pending = (spring, reduced)
    guard view.window != nil else { return }
    run((spring, reduced))
  }

  private func run(_ timing: (spring: Spring, reduced: Bool), progress: CGFloat = 0) {
    pending = nil
    let shape = timing.reduced ? Motion.stageReduced : Self.ramp(over: timing.spring)
    let animator = UIViewPropertyAnimator(duration: shape.duration, timingParameters: UICubicTimingParameters(controlPoint1: shape.start, controlPoint2: shape.end))
    animator.addAnimations { [view, material] in view.effect = UIBlurEffect(style: material) }
    animator.pausesOnCompletion = true
    if progress > 0 {
      animator.pauseAnimation()
      animator.fractionComplete = progress
    }
    if progress < 1 { animator.startAnimation() }
    self.animator = animator
  }

  private static func ramp(over spring: Spring) -> ArdiaDesign.MotionCurve {
    ArdiaDesign.MotionCurve(0.35, 0, 0.25, 1, duration: spring.time(toReach: Self.rampReach))
  }

  private static let rampReach: CGFloat = 0.95

  static func material(clarity: Double) -> UIBlurEffect.Style {
    let clarity = GlassClarity.clamp(clarity)
    if clarity < Self.frostedBelow { return .systemMaterial }
    if clarity > Self.clearAbove { return .systemUltraThinMaterial }
    return .systemThinMaterial
  }

  private static let frostedBelow = 0.25
  private static let clearAbove = 0.75

  func clear() {
    isShown = false
    pending = nil
    if let animator, animator.state == .active {
      animator.stopAnimation(true)
    }
    animator = nil
    view.effect = nil
    view.removeFromSuperview()
  }
}
