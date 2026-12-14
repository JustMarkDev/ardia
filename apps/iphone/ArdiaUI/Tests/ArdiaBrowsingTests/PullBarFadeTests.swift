import ArdiaDesign
import CoreGraphics
import Testing
@testable import ArdiaBrowsing

@Suite struct PullBarFadeTests {
  static let pose = DeckTransitionPose(
    pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874),
    cardFrame: CGRect(x: 69, y: 163, width: 263.3, height: 572.5),
    pageCorner: 62,
    cardCorner: 13
  )

  @Test func `the bar glyphs fade between 8 and 44 points of rise, like Expo's pullBarGlyphs`() {
    #expect(PullBarFade.glyphs(rise: 0) == 1)
    #expect(PullBarFade.glyphs(rise: 8) == 1)
    #expect(abs(PullBarFade.glyphs(rise: 26) - 0.5) < 0.0001)
    #expect(PullBarFade.glyphs(rise: 44) == 0)
    #expect(PullBarFade.glyphs(rise: 300) == 0)
  }

  @Test func `rise is the shrink times the reach below the card, at least 80 points`() {
    let reach = PullBarFade.reach(pose: Self.pose)
    #expect(abs(reach - (874 - 735.5)) < 0.0001)
    #expect(abs(PullBarFade.rise(progress: 0.2, pose: Self.pose) - 0.2 * reach) < 0.0001)
    #expect(PullBarFade.rise(progress: 0.5, pose: nil) == 0)
    let low = DeckTransitionPose(pageFrame: Self.pose.pageFrame, cardFrame: CGRect(x: 0, y: 300, width: 263, height: 572), pageCorner: 62, cardCorner: 13)
    #expect(PullBarFade.reach(pose: low) == 80)
  }

  @Test func `the bar stays whole at the start of a pull and fades progressively instead of at once`() {
    #expect(PullBarFade.glyphs(progress: 0.05, pose: Self.pose) == 1)
    let partway = PullBarFade.glyphs(progress: 0.18, pose: Self.pose)
    #expect(partway > 0.1 && partway < 0.9)
    #expect(PullBarFade.glyphs(progress: 0.4, pose: Self.pose) == 0)
  }
}
