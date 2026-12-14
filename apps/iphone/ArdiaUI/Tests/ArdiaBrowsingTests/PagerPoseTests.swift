import CoreGraphics
import Testing
@testable import ArdiaBrowsing

@Suite struct PagerPoseTests {
  static let stride: CGFloat = 414

  static func pose(_ step: Int, origin: Int = 0, offset: CGFloat, before: Int = 1, after: Int = 1) -> PagerPose.Pose {
    PagerPose.pose(step: step, origin: origin, offset: offset, stride: stride, before: before, after: after, reduceMotion: false)
  }

  @Test func `the page you swipe away from recedes, shrinks and dims while the next one slides over it`() {
    let current = Self.pose(0, offset: -207)
    #expect(abs(current.x - -207 * PagerPose.parallax) < 0.001)
    #expect(abs(current.scale - (1 - (1 - PagerPose.recededScale) * 0.5)) < 0.001)
    #expect(abs(current.dim - PagerPose.recededDim * 0.5) < 0.001)
    #expect(!current.onTop)
    let next = Self.pose(1, offset: -207)
    #expect(next.x == 207)
    #expect(next.scale == 1 && next.dim == 0)
    #expect(next.onTop && abs(next.shadow - 0.5) < 0.001)
  }

  @Test func `going back slides the previous page over from the left`() {
    let previous = Self.pose(-1, offset: 100)
    #expect(previous.x == -314 && previous.onTop)
    #expect(Self.pose(0, offset: 100).x == 30)
  }

  @Test func `with nothing on that side the page rubber bands with a slight shrink and no dim`() {
    let edge = Self.pose(0, offset: -40, after: 0)
    #expect(edge.x == -40 && edge.dim == 0)
    #expect(edge.scale < 1 && edge.scale >= 1 - PagerPose.edgeScale)
  }

  @Test func `after a commit the page it came from keeps receding while the new one settles`() {
    let old = Self.pose(-1, origin: -1, offset: 164, before: 2, after: 2)
    #expect(!old.onTop && old.dim > 0)
    let new = Self.pose(0, origin: -1, offset: 164, before: 2, after: 2)
    #expect(new.onTop && new.x == 164)
  }

  @Test func `at rest the page sits flat`() {
    #expect(Self.pose(0, offset: 0) == PagerPose.Pose(x: 0, scale: 1, dim: 0, shadow: 0, onTop: false))
  }
}
