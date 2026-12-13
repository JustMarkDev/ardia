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
  }

  func installPinchToSummarize() {
    guard let webView, !(webView.gestureRecognizers ?? []).contains(where: { $0 is PagePinchRecognizer }) else { return }
    let recognizer = PagePinchRecognizer.make()
    recognizer.zoomer = webView.scrollView
    recognizer.mayBegin = { [weak self] in self?.pinchMayBegin ?? false }
    recognizer.moment = { [weak self] in self?.pinchMoment }
    recognizer.onHeld = { [weak webView] hold in
      webView?.layer.sublayerTransform = PagePinchLook.transform(for: hold)
    }
    recognizer.onLetGo = { [weak self, weak webView] fired in
      if let layer = webView?.layer { PagePinchLook.release(layer) }
      if fired { self?.summarize() }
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
  static let followShare: CGFloat = 0.12
  static let releaseKey = "ardia.pinchRelease"

  static func transform(for hold: PagePinchRecognizer.Hold) -> CATransform3D {
    let height = CGFloat(PagePinch.shownScale(for: hold.scale))
    let width = CGFloat(PagePinch.shownWidthScale(for: hold.scale))
    let moved = CATransform3DMakeTranslation(hold.shift.x * followShare, hold.shift.y * followShare, 0)
    return CATransform3DScale(moved, width, height, 1)
  }

  static func release(_ layer: CALayer) {
    let from = layer.presentation()?.sublayerTransform ?? layer.sublayerTransform
    layer.sublayerTransform = CATransform3DIdentity
    guard !CATransform3DIsIdentity(from), !UIAccessibility.isReduceMotionEnabled else { return }
    let animation = CASpringAnimation(perceptualDuration: 0.3, bounce: 0)
    animation.keyPath = "sublayerTransform"
    animation.fromValue = NSValue(caTransform3D: from)
    animation.toValue = NSValue(caTransform3D: CATransform3DIdentity)
    layer.add(animation, forKey: releaseKey)
  }
}
#endif
