#if canImport(UIKit) && canImport(WebKit)
import ArdiaSystem
import Foundation
import QuartzCore
import UIKit
import WebKit

extension WebTab {
  public func summarize() {
    guard let webView, let summarizer = session?.summarizer else { return }
    summaryTask?.cancel()
    if let unavailable = summarizer.availability() {
      state.summary = .unavailable(unavailable)
      return
    }
    if state.summarySnapshot == nil {
      captureSummarySnapshot(from: webView)
    }
    state.summary = .reading
    let generation = loginArmed.document
    summaryTask = Task { [weak self, weak webView] in
      guard let webView else { return }
      let content = try? await ReadableContent.extract(from: webView)
      guard let self, !Task.isCancelled, self.loginArmed.document == generation, self.state.summary != nil else { return }
      guard let content, PageSummaryDigest.isSummarizable(content) else {
        self.state.summary = .unavailable(.noText)
        return
      }
      let result = await summarizer.summarize(content) { [weak self] partial in
        guard let self, !Task.isCancelled, self.loginArmed.document == generation, self.state.summary != nil else { return }
        self.state.summary = .writing(partial)
      }
      guard !Task.isCancelled, self.loginArmed.document == generation, self.state.summary != nil else { return }
      self.state.summary = result.map(SummaryPhase.done) ?? .unavailable(.failed)
    }
  }

  public func summaryForIntent() async -> PageSummaryOutcome {
    guard !isPrivate, let webView, let summarizer = session?.summarizer else { return .notLoaded }
    if let unavailable = summarizer.availability() { return .unavailable(unavailable.message) }
    let generation = loginArmed.document
    guard let content = try? await ReadableContent.extract(from: webView), PageSummaryDigest.isSummarizable(content) else {
      return .unavailable(SummaryUnavailable.noText.message)
    }
    guard loginArmed.document == generation else { return .notLoaded }
    guard let result = await summarizer.summarize(content, onPartial: { _ in }) else {
      return .unavailable(SummaryUnavailable.failed.message)
    }
    return .summary(result.plainText)
  }

  public func closeSummary() {
    summaryTask?.cancel()
    state.summary = nil
    state.summarySnapshot = nil
  }

  private func captureSummarySnapshot(from webView: WKWebView) {
    let bounds = webView.bounds
    guard bounds.width > 0, bounds.height > 0 else { return }
    let format = UIGraphicsImageRendererFormat()
    format.opaque = true
    format.scale = min(webView.traitCollection.displayScale, 2)
    let drawn = UIGraphicsImageRenderer(size: bounds.size, format: format).image { _ in
      webView.drawHierarchy(in: bounds, afterScreenUpdates: false)
    }
    state.summarySnapshot = drawn
  }

  func installPinchToSummarize() {
    guard let webView, !(webView.gestureRecognizers ?? []).contains(where: { $0 is PagePinchRecognizer }) else { return }
    let recognizer = PagePinchRecognizer.make()
    recognizer.zoomer = webView.scrollView
    recognizer.mayBegin = { [weak self] in self?.pinchMayBegin ?? false }
    recognizer.moment = { [weak self] in self?.pinchMoment }
    recognizer.onTaken = { [weak self, weak webView] in
      if let webView { self?.captureSummarySnapshot(from: webView) }
    }
    recognizer.onHeld = { [weak webView] hold in
      guard let webView else { return }
      PagePinchLook.apply(hold, to: webView)
    }
    recognizer.onLetGo = { [weak self, weak webView] fired in
      if let webView { PagePinchLook.release(webView, animated: !fired) }
      if fired {
        self?.summarize()
      } else {
        self?.state.summarySnapshot = nil
      }
    }
    webView.addGestureRecognizer(recognizer)
  }

  private var pinchMayBegin: Bool {
    guard let summarizer = session?.summarizer, summarizer.isEnabled else { return false }
    return state.isLive && state.isReadable && state.summary == nil && state.reader == nil && !state.isFindPresented
  }

  private var pinchMoment: PagePinch.Moment? {
    guard let webView else { return nil }
    let scroll = webView.scrollView
    return PagePinch.Moment(
      page: id, navigation: loginArmed.document, zoomScale: Double(scroll.zoomScale), minimumZoomScale: Double(scroll.minimumZoomScale),
      isVisible: state.isLive, isLoading: state.isLoading
    )
  }
}

enum PagePinchLook {
  static let followShare: CGFloat = 0.14
  static let restingCorner: CGFloat = 24
  static let releaseKey = "ardia.pinchRelease"
  static let cornerKey = "ardia.pinchCorner"

  static func transform(for hold: PagePinchRecognizer.Hold, size: CGSize) -> CATransform3D {
    let height = CGFloat(PagePinch.shownScale(for: hold.scale))
    let width = CGFloat(PagePinch.shownWidthScale(for: hold.scale))
    var t = CATransform3DIdentity
    t.m34 = -1.0 / (6.0 * max(size.width, size.height, 1))
    let foldProgress = min(max((1 - height) * 8, 0), 1)
    t = CATransform3DTranslate(t, hold.shift.x * followShare, hold.shift.y * followShare, 0)
    t = CATransform3DRotate(t, -foldProgress * (8 * .pi / 180), 1, 0, 0)
    return CATransform3DScale(t, width, height, 1)
  }

  static func corner(for hold: PagePinchRecognizer.Hold) -> CGFloat {
    let height = CGFloat(PagePinch.shownScale(for: hold.scale))
    return min(max((1 - height) * 10, 0), 1) * restingCorner
  }

  static func apply(_ hold: PagePinchRecognizer.Hold, to webView: WKWebView) {
    let radius = corner(for: hold)
    webView.layer.cornerCurve = .continuous
    webView.layer.masksToBounds = radius > 0.5
    webView.layer.cornerRadius = radius
    webView.layer.sublayerTransform = transform(for: hold, size: webView.bounds.size)
  }

  static func release(_ webView: WKWebView, animated: Bool) {
    let layer = webView.layer
    let fromTransform = layer.presentation()?.sublayerTransform ?? layer.sublayerTransform
    let fromCorner = layer.presentation()?.cornerRadius ?? layer.cornerRadius
    layer.sublayerTransform = CATransform3DIdentity
    layer.cornerRadius = 0
    layer.masksToBounds = false
    guard animated, !UIAccessibility.isReduceMotionEnabled else { return }
    if !CATransform3DIsIdentity(fromTransform) {
      let animation = CASpringAnimation(perceptualDuration: 0.3, bounce: 0)
      animation.keyPath = "sublayerTransform"
      animation.fromValue = NSValue(caTransform3D: fromTransform)
      animation.toValue = NSValue(caTransform3D: CATransform3DIdentity)
      layer.add(animation, forKey: releaseKey)
    }
    if fromCorner > 0.5 {
      let cornerAnimation = CASpringAnimation(perceptualDuration: 0.3, bounce: 0)
      cornerAnimation.keyPath = "cornerRadius"
      cornerAnimation.fromValue = fromCorner
      cornerAnimation.toValue = 0
      layer.add(cornerAnimation, forKey: cornerKey)
    }
  }
}
#endif
