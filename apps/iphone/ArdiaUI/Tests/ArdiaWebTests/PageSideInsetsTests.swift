import CoreGraphics
import Testing
@testable import ArdiaWeb

struct PageSideInsetsTests {
  @Test func `an upright iPhone keeps the page inset exactly as before`() {
    let upright = PageSideInsets(top: 62, left: 0, bottom: 34, right: 0)
    #expect(!upright.laysOutInsideSides)
    #expect(upright.contentTop(wanted: 62) == 62)
    #expect(upright.contentBottom == 0)
  }

  @Test func `the closed Duo lays the page out inside its strip and keeps the same top and bottom`() {
    let closed = PageSideInsets(top: 0, left: 0, bottom: 34, right: 84)
    #expect(closed.laysOutInsideSides)
    #expect(closed.contentTop(wanted: 0) == 0)
    #expect(closed.contentBottom == -34)
    #expect(closed.contentBottom + closed.bottom == 0)
  }

  @Test func `a landscape iPhone with a status bar still clears it exactly once`() {
    let landscape = PageSideInsets(top: 20, left: 62, bottom: 21, right: 62)
    #expect(landscape.laysOutInsideSides)
    #expect(landscape.contentTop(wanted: 20) + landscape.top == 20)
    #expect(landscape.contentBottom + landscape.bottom == 0)
  }
}
