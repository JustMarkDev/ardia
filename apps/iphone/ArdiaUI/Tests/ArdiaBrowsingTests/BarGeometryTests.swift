import ArdiaDesign
import CoreGraphics
import SwiftUI
import Testing
@testable import ArdiaBrowsing
@testable import ArdiaWeb

@Suite struct BarGeometryTests {
  let geometry = BarGeometry(screen: CGSize(width: 402, height: 874))

  @Test func `the bar sits at a 15 point bottom margin on a 402 by 874 iPhone`() {
    #expect(geometry.insets.edge == 20)
    #expect(geometry.gap == 12)
    #expect(geometry.row == CGRect(x: 20, y: 874 - 63, width: 402 - 40, height: 48))
    #expect(geometry.navButton(forward: false) == CGRect(x: 20, y: 811, width: 48, height: 48))
    #expect(geometry.plusButton == CGRect(x: 334, y: 811, width: 48, height: 48))
    #expect(geometry.address == CGRect(x: 80, y: 811, width: 242, height: 48))
    #expect(geometry.centerY == 835)
    #expect(geometry.sideSlide == 60)
  }

  @Test func `forward history widens the back button into a two slot capsule and narrows the address`() {
    #expect(geometry.navSlot == 44)
    #expect(geometry.navButton(forward: true) == CGRect(x: 20, y: 811, width: 88, height: 48))
    #expect(geometry.address(forward: true) == CGRect(x: 120, y: 811, width: 202, height: 48))
    #expect(geometry.address(forward: false) == geometry.address)
    let largest = BarGeometry(screen: CGSize(width: 402, height: 874), fontScale: 3.1)
    #expect(largest.navSlot == 54)
    #expect(largest.navButton(forward: true).minX == largest.row.minX)
  }

  @Test func `accessibility text grows the bar by part of the text growth and stops at the chrome cap`() {
    #expect(BarGeometry.control(fontScale: 1) == 48)
    #expect(BarGeometry.control(fontScale: 0.8) == 48)
    let largest = BarGeometry(screen: CGSize(width: 402, height: 874), fontScale: 3.1)
    #expect(largest.control == 58)
    #expect(abs(largest.row.maxY - (874 - 15)) < 0.001)
    #expect(largest.toastAnchorBottom == 73)
  }

  @Test func `the compact pill sits 30 points from the bottom and clamps its width`() {
    #expect(geometry.pill(width: 120) == CGRect(x: 141, y: 829, width: 120, height: 30))
    #expect(geometry.pill(width: 10).width == BarGeometry.pillHeight)
    #expect(geometry.pill(width: 900).width == BarGeometry.pillMaxWidth)
    #expect(geometry.pill(width: 120, shift: 12).minX == 153)
  }

  @Test func `the folded pill and the mini player beside it center together as one group`() {
    #expect(BarGeometry.pillShift(besideShowing: false) == 0)
    for width in [CGFloat(10), 120, 900] {
      let pill = geometry.pill(width: width, shift: BarGeometry.pillShift(besideShowing: true))
      let beside = geometry.beside(pillWidth: width)
      #expect(beside.minX - pill.maxX == BarGeometry.besideGap)
      #expect(beside.width == BarGeometry.besideWidth)
      #expect(beside.midY == pill.midY)
      #expect(abs((pill.minX + beside.maxX) / 2 - geometry.screen.width / 2) < 0.001)
    }
  }

  @Test func `landscape safe areas push the row inward`() {
    let wide = BarGeometry(screen: CGSize(width: 874, height: 402), safeLeading: 62, safeTrailing: 62)
    #expect(wide.row.minX == 62 + wide.insets.edge)
    #expect(wide.row.maxX == 874 - 62 - wide.insets.edge)
  }

  @Test func `a square screen falls back to 16 point insets and never loses its controls`() {
    let square = BarGeometry(screen: CGSize(width: 120, height: 400))
    #expect(square.insets.edge == 16)
    #expect(square.address.width >= 0)
    #expect(square.row.width >= square.control * 3 + square.gap * 2)
  }
}

@Suite struct BarTabCountTests {
  @Test(arguments: [(0, "0"), (1, "1"), (42, "42"), (99, "99"), (100, "99+"), (1200, "99+")])
  func `the tabs button counts up to 99 and then shows 99 plus`(count: Int, shown: String) {
    #expect(TabCountText.shown(count) == shown)
  }
}

@Suite struct PageStatusColorTests {
  let theme = RGB(red: 0.1, green: 0.2, blue: 0.3)
  let under = RGB(red: 238.0 / 255, green: 238.0 / 255, blue: 238.0 / 255)

  @Test func `the status band takes the theme color, then the page background`() {
    #expect(PageStatusColor.color(themeColor: theme, backgroundColor: under, failed: false, painted: true, fullscreen: false) == theme)
    #expect(PageStatusColor.color(themeColor: nil, backgroundColor: under, failed: false, painted: true, fullscreen: false) == under)
    #expect(PageStatusColor.color(themeColor: nil, backgroundColor: nil, failed: false, painted: true, fullscreen: false) == nil)
  }

  @Test func `an unpainted, failed or fullscreen page shows no status band`() {
    #expect(PageStatusColor.color(themeColor: theme, backgroundColor: under, failed: false, painted: false, fullscreen: false) == nil)
    #expect(PageStatusColor.color(themeColor: theme, backgroundColor: under, failed: true, painted: true, fullscreen: false) == nil)
    #expect(PageStatusColor.color(themeColor: theme, backgroundColor: under, failed: false, painted: true, fullscreen: true) == nil)
  }

  @Test func `night shade replaces a light page band with dark grey`() {
    #expect(PageStatusColor.color(themeColor: theme, backgroundColor: under, failed: false, painted: true, fullscreen: false, nightShade: true) == PageStatusColor.nightShadeSurface)
    #expect(PageStatusColor.color(themeColor: theme, backgroundColor: under, failed: false, painted: false, fullscreen: false, nightShade: true) == nil)
  }
}

@Suite struct BarPresentationTests {
  @Test(arguments: [
    (BarFoldInput(scrollDirection: .down), BarPresentation.folded),
    (BarFoldInput(scrollDirection: .up), .expanded),
    (BarFoldInput(scrollDirection: .down, pillTapped: true), .expanded),
    (BarFoldInput(collapseEnabled: false, scrollDirection: .down), .expanded),
    (BarFoldInput(scrollDirection: .down, failed: true), .expanded),
    (BarFoldInput(scrollDirection: .down, findOpen: true), .hidden),
    (BarFoldInput(fullscreen: true), .hidden),
  ])
  func `scrolling folds the bar unless something needs it, and find or fullscreen hide it`(input: BarFoldInput, expected: BarPresentation) {
    #expect(input.presentation == expected)
  }
}

@Suite struct BarGestureTests {
  @Test(arguments: [
    (CGSize(width: 20, height: 3), true, true, BarGestureKind.pager),
    (CGSize(width: 16, height: -12), true, true, .pager),
    (CGSize(width: 10, height: -11), true, true, .deckPull),
    (CGSize(width: 12, height: -10), true, true, .pager),
    (CGSize(width: 12, height: -10), true, false, .none),
    (CGSize(width: 8, height: -14), true, true, .deckPull),
    (CGSize(width: 4, height: -30), true, true, .deckPull),
    (CGSize(width: 2, height: 20), true, true, .none),
    (CGSize(width: 4, height: -30), false, true, .none),
    (CGSize(width: 20, height: 3), true, false, .none),
  ])
  func `a sideways drag pages, any other upward drag pulls the deck with no dead angle between them, and down is left to the page`(
    translation: CGSize, pullEnabled: Bool, pagerEnabled: Bool, expected: BarGestureKind
  ) {
    #expect(BarGestureRules.intent(translation: translation, pullEnabled: pullEnabled, pagerEnabled: pagerEnabled) == expected)
  }

  @Test(arguments: [
    (CGFloat(-100), CGFloat(0), 3, 0),
    (-250, 0, 3, 1),
    (-60, -1200, 3, 1),
    (-100, -4000, 3, 1),
    (-100, -4000, 1, 1),
    (-2000, -4000, 9, 1),
    (-300, 2000, 3, 0),
    (-300, 4000, 3, 0),
    (120, 4000, 3, -1),
  ])
  func `a release moves at most one tab, like Expo, and never back past where the drag began`(
    offset: CGFloat, velocity: CGFloat, after: Int, steps: Int
  ) {
    #expect(PagerPhysics.landing(offset: offset, velocity: velocity, stride: 414, before: 3, after: after) == steps)
  }

  @Test func `the pager rubber bands past the first and last tab`() {
    #expect(PagerPhysics.constrain(-200, stride: 414, before: 0, after: 1) == -200)
    let pastFirst = PagerPhysics.constrain(300, stride: 414, before: 0, after: 1)
    #expect(pastFirst > 0 && pastFirst < PagerPhysics.rubberReach)
    let pastLast = PagerPhysics.constrain(-900, stride: 414, before: 0, after: 1)
    #expect(pastLast < -414 && pastLast > -414 - PagerPhysics.rubberReach)
    #expect(PagerPhysics.landing(offset: pastFirst, velocity: 4000, stride: 414, before: 0, after: 1) == 0)
  }

  @Test func `a committed swipe selects the next tab and settles from where the finger let go, moving in the release frame`() {
    let pager = BarPager(now: { 0 })
    pager.configure(stride: 414, before: 1, after: 3)
    pager.begin()
    pager.drag(-250)
    #expect(pager.nearest == 1 && pager.isArmed)
    #expect(pager.end(velocity: 0) == 1)
    #expect(pager.value < 164 && pager.value > 140)
    #expect(pager.before == 2 && pager.after == 2)
    #expect(pager.nearest == 0 && pager.isMoving)
    #expect(pager.origin == -1)
  }

  @Test(arguments: [60, 120])
  func `a tab swipe hands back touches promptly without cutting off the last visible frame`(fps: Int) {
    var time = 0.0
    let pager = BarPager(now: { time })
    pager.configure(stride: 414, before: 1, after: 3)
    pager.begin()
    pager.drag(-250)
    #expect(pager.end(velocity: 0) == 1)
    var previous = pager.value
    for frame in 1...fps {
      time = Double(frame) / Double(fps)
      pager.offset.tick()
      #expect((0...previous).contains(pager.value))
      if !pager.isMoving { break }
      previous = pager.value
    }
    #expect(previous > 0 && previous < 0.33)
    #expect(time <= 0.32)
    #expect(!pager.isMoving && pager.value == 0)
    #expect(pager.visible == 0...0)
  }

  @Test func `catching a settling swipe and flicking again keeps going tab by tab`() {
    let pager = BarPager(now: { 0 })
    pager.configure(stride: 414, before: 0, after: 4)
    var selected = 0
    for _ in 0..<3 {
      pager.hold()
      pager.begin()
      pager.drag(-300)
      selected += pager.end(velocity: -1200)
    }
    #expect(selected == 3)
    #expect(pager.before == 3 && pager.after == 1)
  }

  @Test func `catching a settling swipe hands the receding role to the new page once it passes home`() {
    let pager = BarPager(now: { 0 })
    pager.configure(stride: 414, before: 0, after: 3)
    pager.begin()
    pager.drag(-250)
    #expect(pager.end(velocity: 0) == 1)
    #expect(pager.origin == -1)
    pager.hold()
    pager.begin()
    pager.drag(-100)
    #expect(pager.origin == -1)
    pager.drag(-200)
    #expect(pager.origin == 0)
  }

  @Test func `a swipe that does not commit settles back on the same tab`() {
    let pager = BarPager(now: { 0 })
    pager.configure(stride: 414, before: 1, after: 1)
    pager.begin()
    pager.drag(-100)
    #expect(pager.end(velocity: 0) == 0)
    #expect(pager.value > -100 && pager.value < -90)
    #expect(pager.before == 1 && pager.after == 1)
  }
}

@Suite struct BrowsingLaunchTests {
  @Test func `launch hooks work only in test builds`() {
    let arguments = ["app", "-ArdiaPageURL", "http://127.0.0.1:8000/", "-ArdiaFind", "lorem", "-ArdiaBrowseDelay", "1.5"]
    let test = BrowsingLaunch(isTestBuild: true, arguments: arguments)
    #expect(test.pageURL == "http://127.0.0.1:8000/")
    #expect(test.findQuery == "lorem")
    #expect(test.delay == .milliseconds(1500))
    #expect(BrowsingLaunch(isTestBuild: false, arguments: arguments) == BrowsingLaunch())
    #expect(BrowsingLaunch(isTestBuild: true, arguments: ["-ArdiaBrowseDelay", "1e9"]).delay == .seconds(3))
  }

  @Test func `a page shrinking into the deck is hidden only where a card in front covers it, not in a full-height strip`() {
    let screen = CGRect(x: 0, y: 0, width: 402, height: 874)
    let cover = DeckTransitionCover(frame: CGRect(x: 300, y: 200, width: 260, height: 420), corner: 24)
    let path = PageUncovered(covers: [cover]).path(in: screen)
    #expect(!path.contains(CGPoint(x: 380, y: 400)))
    #expect(path.contains(CGPoint(x: 380, y: 120)))
    #expect(path.contains(CGPoint(x: 380, y: 760)))
    #expect(path.contains(CGPoint(x: 301, y: 201)))
    #expect(path.contains(CGPoint(x: 200, y: 400)))
    #expect(PageUncovered(covers: []).path(in: screen).contains(CGPoint(x: 401, y: 873)))
  }
}
