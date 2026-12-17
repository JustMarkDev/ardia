import ArdiaDesign
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

extension EnvironmentValues {
  @Entry public var searchGlassClarity: Double = 0.5
}

nonisolated enum BackdropMaterial: Equatable, Sendable {
  case frosted
  case standard
  case clear

  static func forClarity(_ clarity: Double) -> BackdropMaterial {
    if clarity < 0.25 { return .frosted }
    if clarity > 0.75 { return .clear }
    return .standard
  }

  var material: Material {
    switch self {
    case .frosted: .regularMaterial
    case .standard: .thinMaterial
    case .clear: .ultraThinMaterial
    }
  }
}

extension Material {
  static func searchBackdrop(clarity: Double) -> Material {
    BackdropMaterial.forClarity(clarity).material
  }
}

nonisolated enum BackdropTiming {
  static let overhang: CGFloat = 480
  static let travelResponse = Motion.snap.response
  static let rampReach = 0.95
  static let ramp = CurveToken(0.35, 0, 0.25, 1, duration: criticalTime(response: travelResponse, toReach: rampReach))
  static let reduced = CurveToken(0, 0, 0.58, 1, duration: 0.2)

  static func curve(reduceMotion: Bool) -> CurveToken {
    reduceMotion ? reduced : ramp
  }

  static func criticalProgress(response: Double, at time: Double) -> Double {
    let omega = 2 * Double.pi / response
    return 1 - (1 + omega * time) * exp(-omega * time)
  }

  static func criticalTime(response: Double, toReach target: Double) -> Double {
    let goal = min(max(target, 0), 0.98)
    guard goal > 0 else { return 0 }
    let limit = response * 2
    var time = 0.0
    while time < limit {
      if criticalProgress(response: response, at: time) >= goal { return time }
      time += 0.002
    }
    return limit
  }
}

struct SearchBackdrop: View {
  @Environment(\.searchGlassClarity) private var clarity
  let shown: Bool
  let incognito: Bool
  let reduceMotion: Bool
  let dimmed: Bool

  var body: some View {
    blur
      .opacity(dimmed ? 0.7 : 1)
      .overlay {
        GlassTokens.searchBackdropShade
          .opacity(shown && dimmed ? 1 : 0)
          .animation(BackdropTiming.curve(reduceMotion: reduceMotion).animation, value: shown)
      }
      .padding(.bottom, -BackdropTiming.overhang)
      .incognitoGlassScheme(incognito)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }

  @ViewBuilder
  private var blur: some View {
    #if canImport(UIKit)
    BackdropBlur(shown: shown, material: .forClarity(clarity), reduceMotion: reduceMotion)
    #else
    Rectangle()
      .fill(Material.searchBackdrop(clarity: clarity))
      .opacity(shown ? 1 : 0)
      .animation(BackdropTiming.curve(reduceMotion: reduceMotion).animation, value: shown)
    #endif
  }
}

#if canImport(UIKit)
private struct BackdropBlur: UIViewRepresentable {
  let shown: Bool
  let material: BackdropMaterial
  let reduceMotion: Bool

  func makeUIView(context: Context) -> BackdropBlurView {
    BackdropBlurView()
  }

  func updateUIView(_ view: BackdropBlurView, context: Context) {
    view.overrideUserInterfaceStyle = context.environment.colorScheme == .dark ? .dark : .light
    view.show(shown, material: material, curve: BackdropTiming.curve(reduceMotion: reduceMotion))
  }
}

private final class BackdropBlurView: UIVisualEffectView {
  private var animator: UIViewPropertyAnimator?
  private var pending: CurveToken?
  private var isShown = false
  private var style = UIBlurEffect.Style.systemThinMaterial

  init() {
    super.init(effect: nil)
    isUserInteractionEnabled = false
    accessibilityElementsHidden = true
  }

  required init?(coder: NSCoder) { nil }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    if window != nil, let pending { Self.animating { run(pending) } }
  }

  private static func animating(_ changes: () -> Void) {
    let enabled = UIView.areAnimationsEnabled
    UIView.setAnimationsEnabled(true)
    changes()
    UIView.setAnimationsEnabled(enabled)
  }

  func show(_ shown: Bool, material: BackdropMaterial, curve: CurveToken) {
    Self.animating { apply(shown, material: material, curve: curve) }
  }

  private func apply(_ shown: Bool, material: BackdropMaterial, curve: CurveToken) {
    let next = material.blurStyle
    if shown, next != style {
      style = next
      if let animator, animator.state == .active {
        let progress = animator.fractionComplete
        animator.stopAnimation(true)
        effect = nil
        isShown = true
        run(curve, progress: progress)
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
      effect = nil
      return
    }
    pending = curve
    guard window != nil else { return }
    run(curve)
  }

  private func run(_ curve: CurveToken, progress: CGFloat = 0) {
    pending = nil
    let timing = UICubicTimingParameters(
      controlPoint1: CGPoint(x: curve.x1, y: curve.y1),
      controlPoint2: CGPoint(x: curve.x2, y: curve.y2)
    )
    let animator = UIViewPropertyAnimator(duration: curve.duration, timingParameters: timing)
    animator.addAnimations { [weak self, style] in self?.effect = UIBlurEffect(style: style) }
    animator.pausesOnCompletion = true
    if progress > 0 {
      animator.pauseAnimation()
      animator.fractionComplete = progress
    }
    if progress < 1 { animator.startAnimation() }
    self.animator = animator
  }

  isolated deinit {
    if animator?.state == .active { animator?.stopAnimation(true) }
  }
}

extension BackdropMaterial {
  fileprivate var blurStyle: UIBlurEffect.Style {
    switch self {
    case .frosted: .systemMaterial
    case .standard: .systemThinMaterial
    case .clear: .systemUltraThinMaterial
    }
  }
}
#endif
