#if canImport(UIKit)
import QuartzCore
import SwiftUI
import UIKit

enum SummaryFoldMotion {
  static let perspective: CGFloat = 1.0 / 6
  static let entryTop: CGFloat = 68 * .pi / 180
  static let entryBottom: CGFloat = 76 * .pi / 180
  static let restingTop: CGFloat = 18 * .pi / 180
  static let restingBottom: CGFloat = .pi - restingTop
  static let restingTopShade: CGFloat = 0.05
  static let restingBottomShade: CGFloat = 0.28
  static let restingCorner: CGFloat = 22
  static let commitDuration: TimeInterval = 0.55
}

final class PageFoldCard: UIView {
  private final class Solid: UIView {
    override class var layerClass: AnyClass { CATransformLayer.self }
  }

  private let solid = Solid()
  private let top = UIImageView()
  private let bottom = UIImageView()
  private let topShade = UIView()
  private let bottomShade = UIView()
  private var link: CADisplayLink?
  private var wobbleStart: CFTimeInterval = 0
  private var wobbleAmount: CGFloat = 0
  private var wobbleTarget: CGFloat = 0
  private var didRest = false
  private var lastSize = CGSize.zero

  init(image: UIImage) {
    super.init(frame: .zero)
    isUserInteractionEnabled = false
    isAccessibilityElement = false
    clipsToBounds = false
    solid.clipsToBounds = false
    addSubview(solid)

    for (panel, shade, isTop) in [(bottom, bottomShade, false), (top, topShade, true)] {
      panel.image = image
      panel.contentMode = .scaleToFill
      panel.clipsToBounds = true
      panel.layer.contentsRect = CGRect(x: 0, y: isTop ? 0 : 0.5, width: 1, height: 0.5)
      panel.layer.anchorPoint = CGPoint(x: 0.5, y: isTop ? 1 : 0)
      panel.layer.isDoubleSided = true
      panel.layer.cornerCurve = .continuous
      panel.layer.maskedCorners = isTop ? [.layerMinXMinYCorner, .layerMaxXMinYCorner] : [.layerMinXMaxYCorner, .layerMaxXMaxYCorner]
      shade.backgroundColor = .black
      shade.alpha = 0
      shade.autoresizingMask = [.flexibleWidth, .flexibleHeight]
      panel.addSubview(shade)
      solid.addSubview(panel)
    }
    bottom.layer.zPosition = -1
    layer.shadowColor = UIColor.black.cgColor
    layer.shadowOpacity = 0.22
    layer.shadowRadius = 24
    layer.shadowOffset = CGSize(width: 0, height: 14)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError() }

  isolated deinit { link?.invalidate() }

  func updateImage(_ image: UIImage) {
    if top.image !== image {
      top.image = image
      bottom.image = image
    }
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    guard bounds.width > 0, bounds.height > 0, bounds.size != lastSize else { return }
    lastSize = bounds.size
    var perspective = CATransform3DIdentity
    perspective.m34 = -SummaryFoldMotion.perspective / max(bounds.width, bounds.height * 2)
    layer.sublayerTransform = perspective
    solid.frame = bounds
    top.bounds = CGRect(x: 0, y: 0, width: bounds.width, height: bounds.height)
    top.layer.position = CGPoint(x: bounds.midX, y: bounds.height)
    topShade.frame = top.bounds
    bottom.bounds = CGRect(x: 0, y: 0, width: bounds.width, height: bounds.height)
    bottom.layer.position = CGPoint(x: bounds.midX, y: bounds.height)
    bottomShade.frame = bottom.bounds
  }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    if window == nil {
      stop()
    } else if !didRest {
      didRest = true
      enterFolded(reduced: UIAccessibility.isReduceMotionEnabled)
    }
  }

  private func turn(_ panel: UIView, to angle: CGFloat) {
    panel.layer.setValue(angle, forKeyPath: "transform.rotation.x")
  }

  private func shade(top topAlpha: CGFloat, bottom bottomAlpha: CGFloat) {
    topShade.backgroundColor = topAlpha < 0 ? .white : .black
    topShade.alpha = abs(topAlpha)
    bottomShade.alpha = bottomAlpha
  }

  private func spring(_ layer: CALayer, _ keyPath: String, to value: CGFloat, duration: TimeInterval) {
    let animation = CASpringAnimation(perceptualDuration: duration, bounce: 0)
    animation.keyPath = keyPath
    animation.fromValue = layer.presentation()?.value(forKeyPath: keyPath) ?? layer.value(forKeyPath: keyPath)
    animation.toValue = value
    layer.setValue(value, forKeyPath: keyPath)
    layer.add(animation, forKey: keyPath)
  }

  func enterFolded(reduced: Bool) {
    if reduced {
      CATransaction.begin()
      CATransaction.setDisableActions(true)
      turn(top, to: 0)
      turn(bottom, to: -SummaryFoldMotion.restingBottom)
      top.layer.cornerRadius = SummaryFoldMotion.restingCorner
      bottom.layer.cornerRadius = SummaryFoldMotion.restingCorner
      shade(top: 0, bottom: SummaryFoldMotion.restingBottomShade)
      CATransaction.commit()
      return
    }
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    turn(top, to: SummaryFoldMotion.entryTop)
    turn(bottom, to: -SummaryFoldMotion.entryBottom)
    top.layer.cornerRadius = 10
    bottom.layer.cornerRadius = 10
    shade(top: -0.14, bottom: 0.14)
    CATransaction.commit()

    spring(top.layer, "transform.rotation.x", to: -SummaryFoldMotion.restingTop, duration: SummaryFoldMotion.commitDuration)
    spring(bottom.layer, "transform.rotation.x", to: -SummaryFoldMotion.restingBottom, duration: SummaryFoldMotion.commitDuration)
    spring(top.layer, "cornerRadius", to: SummaryFoldMotion.restingCorner, duration: SummaryFoldMotion.commitDuration)
    spring(bottom.layer, "cornerRadius", to: SummaryFoldMotion.restingCorner, duration: SummaryFoldMotion.commitDuration)
    UIView.animate(springDuration: SummaryFoldMotion.commitDuration, bounce: 0, options: [.beginFromCurrentState]) {
      self.shade(top: SummaryFoldMotion.restingTopShade, bottom: SummaryFoldMotion.restingBottomShade)
    }
  }

  func wobble(_ on: Bool) {
    wobbleTarget = on ? 1 : 0
    guard link == nil, on, window != nil, !UIAccessibility.isReduceMotionEnabled else { return }
    wobbleStart = CACurrentMediaTime()
    let made = CADisplayLink(target: self, selector: #selector(sway(_:)))
    made.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
    made.add(to: .main, forMode: .common)
    link = made
  }

  func stop() {
    wobbleTarget = 0
    wobbleAmount = 0
    link?.invalidate()
    link = nil
  }

  @objc private func sway(_ link: CADisplayLink) {
    let step = CGFloat(link.targetTimestamp - link.timestamp) / 0.25
    wobbleAmount += (wobbleTarget - wobbleAmount) * min(step, 1)
    if wobbleTarget == 0, wobbleAmount < 0.003 {
      wobbleAmount = 0
      link.invalidate()
      self.link = nil
    }
    let time = CGFloat(link.targetTimestamp - wobbleStart)
    let degree = CGFloat.pi / 180
    var sway = CATransform3DMakeTranslation(0, 5 * wobbleAmount * sin(1.9 * .pi * time), 0)
    let lower = bounds.height
    sway = CATransform3DTranslate(sway, 0, lower, 0)
    sway = CATransform3DRotate(sway, 3 * degree * wobbleAmount * sin(0.9 * .pi * time), 0, 0.7071, 0.7071)
    sway = CATransform3DTranslate(sway, 0, -lower, 0)
    sway = CATransform3DRotate(sway, 2 * degree * wobbleAmount * sin(1.2 * .pi * time), 1, 0, 0)
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    solid.layer.transform = sway
    CATransaction.commit()
  }
}

struct SummaryFoldCardView: UIViewRepresentable {
  let image: UIImage
  let wobbling: Bool

  func makeUIView(context: Context) -> PageFoldCard {
    let card = PageFoldCard(image: image)
    card.wobble(wobbling)
    return card
  }

  func updateUIView(_ card: PageFoldCard, context: Context) {
    card.updateImage(image)
    card.wobble(wobbling)
  }
}
#endif
