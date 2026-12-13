import CoreGraphics
import Testing
@testable import ArdiaBrowsing

struct MiniPlayerSwipeTests {
  let width: CGFloat = 362

  @Test(arguments: [
    (CGFloat(160), CGFloat(0), true),
    (CGFloat(-160), CGFloat(0), true),
    (CGFloat(60), CGFloat(0), false),
    (CGFloat(40), CGFloat(600), true),
    (CGFloat(-40), CGFloat(-600), true),
    (CGFloat(160), CGFloat(-900), false),
    (CGFloat(-30), CGFloat(500), false),
  ])
  func `either flick direction dismisses once its projected landing passes 40 percent`(offset: CGFloat, velocity: CGFloat, dismisses: Bool) {
    #expect(MiniPlayerSwipe.dismisses(offset: offset, velocity: velocity, width: width) == dismisses)
  }

  @Test func `the card leaves on the side the flick was heading and fades with distance`() {
    #expect(MiniPlayerSwipe.exit(offset: 150, velocity: 200, width: width) > width)
    #expect(MiniPlayerSwipe.exit(offset: -150, velocity: -200, width: width) < -width)
    #expect(MiniPlayerSwipe.opacity(offset: 0, width: width) == 1)
    #expect(MiniPlayerSwipe.opacity(offset: -width, width: width) == 0)
    #expect(MiniPlayerSwipe.opacity(offset: 100, width: width) > MiniPlayerSwipe.opacity(offset: 200, width: width))
    #expect(!MiniPlayerSwipe.dismisses(offset: 500, velocity: 0, width: 0))
  }

  @Test func `a tap is ignored while a swipe runs and just after it ends`() {
    #expect(MiniPlayerSwipe.allowsTap(swipedAt: nil, now: 10))
    #expect(!MiniPlayerSwipe.allowsTap(swipedAt: .infinity, now: 10))
    #expect(!MiniPlayerSwipe.allowsTap(swipedAt: 9.9, now: 10))
    #expect(MiniPlayerSwipe.allowsTap(swipedAt: 9, now: 10))
  }
}
