#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI
import UIKit

struct LoadingLine: View {
  static let thickness: CGFloat = 1.5

  let page: PageState
  let color: RGB
  let reduceMotion: Bool

  var body: some View {
    LoadingLineLayer(
      tabKey: page.tabID,
      isLoading: page.isLoading,
      progress: page.progress,
      generation: page.loadGeneration,
      color: color,
      reduceMotion: reduceMotion
    )
  }
}

private struct LoadingLineLayer: UIViewRepresentable {
  let tabKey: String
  let isLoading: Bool
  let progress: Double
  let generation: Int
  let color: RGB
  let reduceMotion: Bool

  func makeUIView(context: Context) -> LoadingLineView {
    LoadingLineView()
  }

  func updateUIView(_ view: LoadingLineView, context: Context) {
    view.lineColor = UIColor(red: color.red, green: color.green, blue: color.blue, alpha: 1)
    view.present(tabKey: tabKey, isLoading: isLoading, progress: progress, generation: generation, reduced: reduceMotion)
  }
}

final class LoadingLineView: UIView {
  private let plate = CALayer()
  private let glow = CAGradientLayer()
  private let frontMask = CAGradientLayer()
  private var motion = PageLoadingMotion()
  private var tabKey: String?
  private var generation = -1
  private var wasLoading = false
  private var fadeStarted = false
  private let timing = PageLoadingTiming.standard
  private static let advanceCurve = CAMediaTimingFunction(controlPoints: 0.23, 1, 0.32, 1)
  private static let creepCurve = CAMediaTimingFunction(controlPoints: 0.1, 0.6, 0.3, 1)
  private static let glowHeight: CGFloat = 20
  private static let glowStops: [(NSNumber, CGFloat)] = [
    (0.0, 0.0),
    (0.25, 0.02),
    (0.50, 0.08),
    (0.72, 0.20),
    (0.88, 0.36),
    (1.0, 0.52),
  ]
  private static let frontMaskStops: [(NSNumber, CGFloat)] = [
    (0.0, 1.0),
    (0.72, 1.0),
    (0.88, 0.40),
    (1.0, 0.0),
  ]

  var lineColor: UIColor = .tintColor {
    didSet { applyColors() }
  }

  override init(frame: CGRect) {
    super.init(frame: frame)
    isUserInteractionEnabled = false
    isAccessibilityElement = false
    clipsToBounds = true
    plate.anchorPoint = CGPoint(x: 0, y: 0.5)
    plate.opacity = 0
    plate.setValue(0, forKeyPath: "transform.scale.x")
    glow.startPoint = CGPoint(x: 0.5, y: 0)
    glow.endPoint = CGPoint(x: 0.5, y: 1)
    glow.locations = Self.glowStops.map(\.0)
    frontMask.startPoint = CGPoint(x: 0, y: 0.5)
    frontMask.endPoint = CGPoint(x: 1, y: 0.5)
    frontMask.locations = Self.frontMaskStops.map(\.0)
    frontMask.colors = Self.frontMaskStops.map { UIColor.white.withAlphaComponent($0.1).cgColor }
    plate.addSublayer(glow)
    plate.mask = frontMask
    layer.addSublayer(plate)
    applyColors()
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { nil }

  override func layoutSubviews() {
    super.layoutSubviews()
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    let width = bounds.width
    let height = bounds.height
    let glowH = min(Self.glowHeight, height)
    plate.bounds = CGRect(x: 0, y: 0, width: width, height: height)
    plate.position = CGPoint(x: 0, y: height / 2)
    glow.frame = CGRect(x: 0, y: max(height - glowH, 0), width: width, height: glowH)
    frontMask.frame = plate.bounds
    CATransaction.commit()
  }

  func present(tabKey: String, isLoading: Bool, progress: Double, generation: Int, reduced: Bool) {
    defer {
      wasLoading = isLoading
      self.generation = generation
    }
    if tabKey != self.tabKey {
      self.tabKey = tabKey
      if case .rest(let fill, let shown) = motion.show(loading: isLoading, progress: progress) {
        rest(fill: fill, shown: shown)
      }
      return
    }
    if isLoading, !wasLoading || generation != self.generation {
      apply(motion.began(progress: progress, reduced: reduced), reduced: reduced)
    } else if isLoading {
      if let step = motion.progressed(progress, reduced: reduced) { apply(step, reduced: reduced) }
    } else if wasLoading {
      if let step = motion.ended() { apply(step, reduced: reduced) }
    }
  }

  private func applyColors() {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    glow.colors = Self.glowStops.map { lineColor.withAlphaComponent($0.1).cgColor }
    CATransaction.commit()
  }

  private var presentedFill: Double {
    let value = plate.presentation()?.value(forKeyPath: "transform.scale.x") as? Double
    return value ?? (plate.value(forKeyPath: "transform.scale.x") as? Double ?? 0)
  }

  private func rest(fill: Double, shown: Bool) {
    plate.removeAllAnimations()
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    plate.setValue(fill, forKeyPath: "transform.scale.x")
    plate.opacity = shown ? 1 : 0
    CATransaction.commit()
    fadeStarted = false
  }

  private func apply(_ step: PageLoadingMotion.Step, reduced: Bool) {
    switch step {
    case .rest(let fill, let shown):
      rest(fill: fill, shown: shown)
    case .start(let to, let creep):
      travel(from: 0, to: to, duration: timing.start, creep: creep, reduced: reduced)
    case .resume(let to, let creep):
      let from = fadeStarted ? 0 : presentedFill
      let resumed = fadeStarted ? (to: to, creep: creep) : PageLoadingMotion.resumed(presented: from, to: to, creep: creep, reduced: reduced)
      travel(from: from, to: resumed.to, duration: timing.start, creep: resumed.creep, reduced: reduced)
    case .advance(let to, let creep):
      travel(from: presentedFill, to: max(to, presentedFill), duration: timing.advance, creep: max(creep, presentedFill), reduced: reduced)
    case .finish:
      finish()
    }
  }

  private func travel(from: Double, to: Double, duration: Double, creep: Double, reduced: Bool) {
    plate.removeAllAnimations()
    fadeStarted = false
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    plate.opacity = 1
    let target = reduced ? to : creep
    plate.setValue(target, forKeyPath: "transform.scale.x")
    CATransaction.commit()
    guard !reduced else { return }
    let reach = CABasicAnimation(keyPath: "transform.scale.x")
    reach.fromValue = from
    reach.toValue = to
    reach.duration = duration
    reach.timingFunction = Self.advanceCurve
    let crawl = CABasicAnimation(keyPath: "transform.scale.x")
    crawl.fromValue = to
    crawl.toValue = creep
    crawl.beginTime = duration
    crawl.duration = timing.creep
    crawl.timingFunction = Self.creepCurve
    crawl.fillMode = .backwards
    let group = CAAnimationGroup()
    group.animations = [reach, crawl]
    group.duration = duration + timing.creep
    plate.add(group, forKey: "travel")
  }

  private func finish() {
    let from = presentedFill
    plate.removeAllAnimations()
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    plate.setValue(1, forKeyPath: "transform.scale.x")
    plate.opacity = 0
    CATransaction.commit()
    let fill = CABasicAnimation(keyPath: "transform.scale.x")
    fill.fromValue = from
    fill.toValue = 1
    fill.duration = timing.finish
    fill.timingFunction = CAMediaTimingFunction(name: .easeOut)
    fill.fillMode = .forwards
    let fade = CABasicAnimation(keyPath: "opacity")
    fade.fromValue = 1
    fade.toValue = 0
    fade.beginTime = timing.finish + timing.hold
    fade.duration = timing.fade
    fade.fillMode = .backwards
    let group = CAAnimationGroup()
    group.animations = [fill, fade]
    group.duration = timing.finish + timing.hold + timing.fade
    CATransaction.begin()
    CATransaction.setCompletionBlock { [weak self] in
      MainActor.assumeIsolated {
        guard let self, self.motion.phase == .finishing else { return }
        self.motion.faded()
        self.rest(fill: 0, shown: false)
      }
    }
    plate.add(group, forKey: "finish")
    CATransaction.commit()
    Task { [weak self, timing] in
      try? await Task.sleep(for: .seconds(timing.finish + timing.hold))
      guard let self, self.motion.phase == .finishing else { return }
      self.fadeStarted = true
    }
  }
}
#endif
