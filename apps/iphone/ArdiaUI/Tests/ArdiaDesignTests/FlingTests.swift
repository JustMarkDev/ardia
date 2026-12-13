import CoreGraphics
import Testing
@testable import ArdiaDesign

struct FlingTests {
  @Test(arguments: [
    (CGFloat(30), CGFloat(0), true),
    (CGFloat(12), CGFloat(0), false),
    (CGFloat(8), CGFloat(200), true),
    (CGFloat(60), CGFloat(-300), false),
    (CGFloat(-20), CGFloat(900), true),
    (CGFloat(0), CGFloat.nan, false),
  ])
  func `a release commits when its projected landing passes the distance`(translation: CGFloat, velocity: CGFloat, commits: Bool) {
    #expect(Fling.commits(translation: translation, velocity: velocity, distance: 24) == commits)
  }

  @Test func `projection matches the system scroll deceleration`() {
    #expect(Fling.projected(10, velocity: 1000) == 509)
    #expect(Fling.projected(.infinity, velocity: 0) == 0)
  }

  @Test func `pulling the wrong way resists more the further it goes and never passes the dimension`() {
    let small = Fling.follow(-20, dimension: 100)
    let large = Fling.follow(-400, dimension: 100)
    #expect(small < 0 && small > -20)
    #expect(large < small && large > -100)
    #expect(Fling.follow(-10_000, dimension: 100) > -100)
    #expect(Fling.follow(35, dimension: 100) == 35)
    #expect(Fling.resisted(0, dimension: 100) == 0)
    #expect(Fling.resisted(50, dimension: 0) == 0)
  }
}
