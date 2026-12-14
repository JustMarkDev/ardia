import ArdiaDesign
import ArdiaDuo
import ArdiaShell
import CoreGraphics
import SwiftUI
import Testing

struct TabRailTests {
  private let open = ScreenSpace(size: CGSize(width: 867, height: 635), safeInsets: EdgeInsets(top: 0, leading: 0, bottom: 34, trailing: 84), hinge: .fullyOpen)

  @Test func `the open Duo's strip under the clock becomes the rail`() throws {
    let rail = try #require(TabRail.frame(space: open, layout: .phone))
    #expect(rail == CGRect(x: 867, y: 108, width: 84, height: 549))
    var half = open
    half.hinge = .partiallyOpen
    #expect(TabRail.frame(space: half, layout: .phone) == rail)
  }

  @Test func `no rail on a closed Duo, a plain iPhone, or the wide and split layouts`() {
    var closed = open
    closed.hinge = .closed
    #expect(TabRail.frame(space: closed, layout: .phone) == nil)
    let landscape = ScreenSpace(size: CGSize(width: 750, height: 381), safeInsets: EdgeInsets(top: 0, leading: 62, bottom: 21, trailing: 62))
    #expect(TabRail.frame(space: landscape, layout: .phone) == nil)
    #expect(TabRail.frame(space: open, layout: .wide) == nil)
    #expect(TabRail.frame(space: open, layout: .split(.init(top: 300, bottom: 320))) == nil)
  }

  @Test func `a narrow strip or a short screen has no rail`() {
    var narrow = open
    narrow.safeInsets.trailing = 40
    #expect(TabRail.frame(space: narrow, layout: .phone) == nil)
    var short = open
    short.size.height = 60
    #expect(TabRail.frame(space: short, layout: .phone) == nil)
  }

  @Test func `a strip on the leading side puts the rail there`() throws {
    var flipped = open
    flipped.safeInsets = EdgeInsets(top: 0, leading: 84, bottom: 34, trailing: 0)
    let rail = try #require(TabRail.frame(space: flipped, layout: .phone))
    #expect(rail.minX == 0)
    #expect(rail.width == 84)
  }

  @Test func `the rail fits one item per 52 points with the first one 44 high`() {
    #expect(TabRail.capacity(height: 20) == 0)
    #expect(TabRail.capacity(height: 44) == 1)
    #expect(TabRail.capacity(height: 95) == 1)
    #expect(TabRail.capacity(height: 96) == 2)
    #expect(TabRail.capacity(height: 549) == 10)
  }

  @Test func `every tab shows when they fit beside the new tab button`() {
    #expect(TabRail.shown(["a", "b", "c"], selected: "b", capacity: 4) == ["a", "b", "c"])
    #expect(TabRail.shown(["a", "b", "c"], selected: "b", capacity: 1) == [])
  }

  @Test func `with more tabs than room the window keeps the selected tab in view`() {
    let tabs = (0..<20).map { "t\($0)" }
    #expect(TabRail.shown(tabs, selected: "t0", capacity: 5) == ["t0", "t1", "t2", "t3"])
    #expect(TabRail.shown(tabs, selected: "t10", capacity: 5) == ["t8", "t9", "t10", "t11"])
    #expect(TabRail.shown(tabs, selected: "t19", capacity: 5) == ["t16", "t17", "t18", "t19"])
    #expect(TabRail.shown(tabs, selected: "missing", capacity: 5) == ["t0", "t1", "t2", "t3"])
    #expect(TabRail.shown(tabs, selected: nil, capacity: 5).count == 4)
  }

  @Test func `tab titles fall back to the host and then to New Tab`() {
    let titled = CoreTab(id: "a", url: "https://www.example.com/a", title: "Example", isPrivate: false, lastActiveMs: 0)
    let untitled = CoreTab(id: "b", url: "https://www.example.com/a", title: "", isPrivate: false, lastActiveMs: 0)
    let blank = CoreTab(id: "c", url: "", title: "", isPrivate: false, lastActiveMs: 0)
    #expect(DuoTabTitle.title(titled) == "Example")
    #expect(DuoTabTitle.title(untitled) == "example.com")
    #expect(DuoTabTitle.title(blank) == DuoTabTitle.newTab)
  }

  @Test func `hiding the sidebar on an empty deck leaves the deck, and a deck with a page hands back to it`() {
    let page = CoreTab(id: "a", url: "https://example.com", title: "", isPrivate: false, lastActiveMs: 0)
    let empty = CoreTab(id: "b", url: "", title: "", isPrivate: false, lastActiveMs: 0)
    #expect(DuoSidebarState.leavesDeck(hiding: true, surface: .deck, selected: nil))
    #expect(!DuoSidebarState.leavesDeck(hiding: false, surface: .deck, selected: nil))
    #expect(!DuoSidebarState.leavesDeck(hiding: true, surface: .browsing, selected: nil))
    #expect(!DuoSidebarState.leavesDeck(hiding: true, surface: .deck, selected: page))
    #expect(DuoSidebarState.handsDeckBack(surface: .deck, selected: page))
    #expect(!DuoSidebarState.handsDeckBack(surface: .deck, selected: empty))
    #expect(!DuoSidebarState.handsDeckBack(surface: .browsing, selected: page))
  }

  @Test func `the sidebar state only changes when asked to`() {
    let state = DuoSidebarState()
    #expect(!state.isShown)
    state.show(true)
    #expect(state.isShown)
    state.show(false)
    #expect(!state.isShown)
  }

  @Test func `each time the sidebar opens it counts a new opening so its pins reload`() {
    let state = DuoSidebarState()
    #expect(state.openings == 0)
    state.show(true)
    state.show(true)
    #expect(state.openings == 1)
    state.show(false)
    #expect(state.openings == 1)
    state.show(true)
    #expect(state.openings == 2)
  }
}
