#if canImport(UIKit) && canImport(WebKit)
import SwiftUI
import UIKit
import WebKit

public struct WebPageView: UIViewRepresentable {
  let tab: WebTab
  let webView: WKWebView?
  let topInset: CGFloat
  let bottomInset: CGFloat

  public init(tab: WebTab, topInset: CGFloat, bottomInset: CGFloat) {
    self.tab = tab
    webView = tab.webView
    self.topInset = topInset
    self.bottomInset = bottomInset
  }

  public func makeUIView(context: Context) -> PageContainerView {
    PageContainerView()
  }

  public func updateUIView(_ container: PageContainerView, context: Context) {
    container.host(webView, tab: tab)
    tab.setInsets(top: topInset, bottom: bottomInset)
  }

  public static func dismantleUIView(_ container: PageContainerView, coordinator: ()) {
    container.host(nil, tab: nil)
  }
}

public final class PageContainerView: UIView {
  private weak var hosted: WKWebView?
  private weak var tab: WebTab?

  override init(frame: CGRect) {
    super.init(frame: frame)
    backgroundColor = .systemBackground
    clipsToBounds = true
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { nil }

  override public var frame: CGRect {
    get { super.frame }
    set { keepingTop { super.frame = newValue } }
  }

  override public var bounds: CGRect {
    get { super.bounds }
    set { keepingTop { super.bounds = newValue } }
  }

  private func keepingTop(_ resize: () -> Void) {
    guard let hosted, hosted.superview === self else { return resize() }
    let scroll = hosted.scrollView
    let top = -hosted.obscuredContentInsets.top
    let wasAtTop = top < 0 && scroll.contentOffset.y <= top + 0.5 && !scroll.isTracking
    resize()
    if wasAtTop, scroll.contentOffset.y > top { scroll.contentOffset.y = top }
  }

  func host(_ webView: WKWebView?, tab: WebTab?) {
    guard hosted !== webView else { return }
    if let hosted, hosted.superview === self { hosted.removeFromSuperview() }
    hosted = webView
    self.tab = tab
    guard let webView else { return }
    webView.removeFromSuperview()
    webView.frame = bounds
    webView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    addSubview(webView)
    tab?.movedToWindow(window != nil)
  }

  override public func didMoveToWindow() {
    super.didMoveToWindow()
    guard let hosted, hosted.superview === self else { return }
    tab?.movedToWindow(window != nil)
  }

  override public func safeAreaInsetsDidChange() {
    super.safeAreaInsetsDidChange()
    guard let hosted, hosted.superview === self else { return }
    tab?.safeAreaChanged()
  }
}

public struct ScrollEdgeAnchor: UIViewRepresentable {
  let scrollView: UIScrollView?

  public init(scrollView: UIScrollView?) {
    self.scrollView = scrollView
  }

  public func makeUIView(context: Context) -> UIView {
    let view = UIView()
    view.isUserInteractionEnabled = false
    let interaction = UIScrollEdgeElementContainerInteraction()
    interaction.edge = .bottom
    view.addInteraction(interaction)
    return view
  }

  public func updateUIView(_ view: UIView, context: Context) {
    for case let interaction as UIScrollEdgeElementContainerInteraction in view.interactions where interaction.scrollView !== scrollView {
      interaction.scrollView = scrollView
    }
  }
}
#endif
