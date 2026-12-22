import Testing
import UIKit
import WebKit
@testable import ArdiaWeb

@Suite("A page keeps its top band while it moves to or from Tabs")
struct PageInsetHoldTests {
  static let screen = CGRect(x: 0, y: 0, width: 402, height: 874)

  @Test("The scroll position and inset stay put as the safe area falls away and comes back", arguments: [true, false])
  func heldWhileMoving(atTop: Bool) throws {
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "moving", isPrivate: true, url: nil, title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let scroll = try #require(tab.webView).scrollView
    let controller = UIViewController()
    let window = try #require((UIWindow.self as NSObject.Type).init() as? UIWindow)
    window.frame = Self.screen
    window.rootViewController = controller
    controller.view.frame = Self.screen
    window.makeKeyAndVisible()
    let container = PageContainerView(frame: Self.screen)
    controller.view.addSubview(container)
    window.layoutIfNeeded()
    let top = container.safeAreaInsets.top
    try #require(top > 0)
    container.host(tab.webView, tab: tab)
    tab.setInsets(top: top, bottom: 0)
    scroll.contentSize = CGSize(width: 402, height: 3000)
    window.layoutIfNeeded()
    let offset = atTop ? -top : 300
    scroll.contentOffset.y = offset

    tab.setInsets(top: top, bottom: 0, held: container.safeAreaInsets)
    for y in [CGFloat(9), 52, 88, 163, 88, 52, 9, 0] {
      container.transform = CGAffineTransform(translationX: 0, y: y)
      window.layoutIfNeeded()
      #expect(scroll.adjustedContentInset.top == top)
      #expect(scroll.contentOffset.y == offset)
    }

    tab.setInsets(top: top, bottom: 0)
    window.layoutIfNeeded()
    #expect(scroll.contentInsetAdjustmentBehavior == .always)
    #expect(scroll.adjustedContentInset.top == top)
    #expect(scroll.contentOffset.y == offset)
  }

  @Test("In landscape the page keeps following the safe area, so it stays clear of the camera")
  func landscapeIsNotHeld() throws {
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "landscape", isPrivate: true, url: nil, title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let scroll = try #require(tab.webView).scrollView
    tab.setInsets(top: 0, bottom: 0, held: UIEdgeInsets(top: 0, left: 62, bottom: 21, right: 62))
    #expect(scroll.contentInsetAdjustmentBehavior == .always)
    tab.setInsets(top: 62, bottom: 0, held: UIEdgeInsets(top: 62, left: 0, bottom: 34, right: 0))
    #expect(scroll.contentInsetAdjustmentBehavior == .never)
  }
}
