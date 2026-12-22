#if canImport(UIKit) && canImport(WebKit)
import SwiftUI
import UIKit
import WebKit

public struct WebPageView: UIViewRepresentable {
  let tab: WebTab
  let webView: WKWebView?
  let topInset: CGFloat
  let bottomInset: CGFloat
  let heldInsets: UIEdgeInsets?

  public init(tab: WebTab, topInset: CGFloat, bottomInset: CGFloat, heldInsets: EdgeInsets? = nil) {
    self.tab = tab
    webView = tab.state.isFloatingVideo ? nil : tab.webView
    self.topInset = topInset
    self.bottomInset = bottomInset
    self.heldInsets = heldInsets.map { UIEdgeInsets(top: $0.top, left: $0.leading, bottom: $0.bottom, right: $0.trailing) }
  }

  public func makeUIView(context: Context) -> PageContainerView {
    PageContainerView()
  }

  public func updateUIView(_ container: PageContainerView, context: Context) {
    let page = tab.state.isFloatingVideo ? nil : webView
    container.host(page, tab: tab)
    if tab.pageContainer === container { tab.setInsets(top: topInset, bottom: bottomInset, held: heldInsets) }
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
    guard let hosted, hosted.superview === self, hosted.fullscreenState == .notInFullscreen else { return resize() }
    let scroll = hosted.scrollView
    let top = -hosted.obscuredContentInsets.top
    let wasAtTop = top < 0 && scroll.contentOffset.y <= top + 0.5 && !scroll.isTracking
    resize()
    if wasAtTop, scroll.contentOffset.y > top { scroll.contentOffset.y = top }
  }

  func host(_ webView: WKWebView?, tab: WebTab?) {
    let changed = hosted !== webView || self.tab !== tab
    if changed {
      if self.tab?.pageContainer === self { self.tab?.pageContainer = nil }
      if let hosted, hosted.superview === self, hosted.fullscreenState == .notInFullscreen {
        hosted.removeFromSuperview()
      }
      hosted = webView
      self.tab = tab
    }
    guard let webView, let tab, tab.webView === webView else { return }
    if changed || tab.pageContainer == nil { tab.pageContainer = self }
    if webView.superview !== self { showInline(webView) }
  }

  func showInline(_ webView: WKWebView, returningFromFullscreen: Bool = false) {
    guard let tab, tab.pageContainer === self, hosted === webView, tab.webView === webView,
      !tab.state.isFullscreen, webView.fullscreenState == .notInFullscreen else { return }
    if webView.superview !== self { webView.removeFromSuperview() }
    if webView.frame != bounds { webView.frame = bounds }
    webView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    if webView.superview !== self { addSubview(webView) }
    if returningFromFullscreen {
      bringSubviewToFront(webView)
      tab.safeAreaChanged()
    }
    tab.movedToWindow(window != nil, returningFromFullscreen: returningFromFullscreen)
  }

  override public func didMoveToWindow() {
    super.didMoveToWindow()
    guard let hosted, tab?.pageContainer === self else { return }
    if hosted.superview === self {
      tab?.movedToWindow(window != nil)
    } else if window != nil {
      showInline(hosted)
    }
  }

  override public func layoutSubviews() {
    super.layoutSubviews()
    guard let hosted, hosted.superview === self, tab?.pageContainer === self else { return }
    tab?.safeAreaChanged()
  }

  override public func safeAreaInsetsDidChange() {
    super.safeAreaInsetsDidChange()
    guard let hosted, hosted.superview === self, tab?.pageContainer === self else { return }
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
