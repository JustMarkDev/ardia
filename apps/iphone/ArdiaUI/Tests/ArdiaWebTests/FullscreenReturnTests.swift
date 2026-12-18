#if canImport(UIKit) && canImport(WebKit)
import Testing
import UIKit
import WebKit
@testable import ArdiaWeb

@Suite struct FullscreenReturnTests {
  private let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
  private let frame = CGRect(x: 0, y: 0, width: 390, height: 844)

  private func makeTab() -> WebTab {
    let tab = WebTab(id: "video", isPrivate: true, url: nil, title: "", session: session)
    tab.makeLive()
    return tab
  }

  @Test func theSameViewCanReturnDetachedOrUnderAStillImage() throws {
    let tab = makeTab()
    defer { tab.discard() }
    let view = try #require(tab.webView)
    let container = PageContainerView(frame: frame)
    container.host(view, tab: tab)
    view.removeFromSuperview()
    container.host(view, tab: tab)
    #expect(view.superview === container)
    let cover = UIView(frame: frame)
    container.addSubview(cover)
    view.frame = .zero
    container.showInline(view, returningFromFullscreen: true)
    #expect(view.frame == container.bounds)
    #expect(container.subviews.last === view)
    #expect(container.hitTest(CGPoint(x: 100, y: 100), with: nil)?.isDescendant(of: view) == true)
    #expect(tab.webView === view)
  }

  @Test func onlyTheCurrentHostCanReclaimThePageAfterExit() throws {
    let tab = makeTab()
    defer { tab.discard() }
    let view = try #require(tab.webView)
    let original = PageContainerView(frame: frame)
    let replacement = PageContainerView(frame: frame)
    let player = UIView(frame: frame)
    original.host(view, tab: tab)
    tab.state.isFullscreen = true
    player.addSubview(view)
    replacement.host(view, tab: tab)
    replacement.showInline(view, returningFromFullscreen: true)
    #expect(view.superview === player)
    original.addSubview(view)
    tab.state.isFullscreen = false
    replacement.showInline(view, returningFromFullscreen: true)
    original.host(view, tab: tab)
    original.host(nil, tab: nil)
    #expect(view.superview === replacement)
    #expect(tab.pageContainer === replacement)
  }

  @Test func aLateExitCannotReviveAClosedTab() throws {
    let tab = makeTab()
    let view = try #require(tab.webView)
    let container = PageContainerView(frame: frame)
    container.host(view, tab: tab)
    tab.state.isFullscreen = true
    tab.discard()
    container.showInline(view, returningFromFullscreen: true)
    #expect(view.superview == nil)
    #expect(tab.pageContainer == nil)
    #expect(!tab.state.isFullscreen)
  }

  @Test func returningReleasesAPaintedPageWithoutWaitingForScript() {
    let tab = makeTab()
    defer { tab.discard() }
    tab.movedToWindow(true, returningFromFullscreen: true)
    #expect(!tab.state.isOnScreen)
    tab.state.hasPainted = true
    tab.movedToWindow(true, returningFromFullscreen: true)
    #expect(tab.state.isOnScreen)
    tab.movedToWindow(false, returningFromFullscreen: true)
    #expect(!tab.state.isOnScreen)
  }
}
#endif
