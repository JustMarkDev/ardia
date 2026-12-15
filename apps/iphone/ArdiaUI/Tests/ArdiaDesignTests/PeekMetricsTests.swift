import ArdiaDesign
import CoreGraphics
import SwiftUI
import Testing

struct PeekMetricsTests {
  @Test func `an upright iPhone peek sits 12 inside the safe area on every side`() {
    let region = CGRect(x: 0, y: 0, width: 402, height: 874)
    let card = PeekMetrics.cardFrame(region: region, insets: EdgeInsets(top: 62, leading: 0, bottom: 34, trailing: 0), margin: PeekMetrics.margin)
    #expect(card == CGRect(x: 12, y: 74, width: 378, height: 754))
  }

  @Test func `a sideways iPhone keeps the card clear of the camera housing`() {
    let region = CGRect(x: 0, y: 0, width: 874, height: 402)
    let card = PeekMetrics.cardFrame(region: region, insets: EdgeInsets(top: 0, leading: 62, bottom: 21, trailing: 62), margin: PeekMetrics.margin)
    #expect(card.minX >= 74)
    #expect(card.maxX <= 874 - 74)
    #expect(abs(card.maxY - 369) < 0.001)
    #expect(card.width == PeekMetrics.maxWidth)
    #expect(card.midX == region.midX)
  }

  @Test func `a Duo peek stays inside the page card and above the home indicator`() {
    let page = CGRect(x: 11, y: 63, width: 647, height: 874)
    let card = PeekMetrics.cardFrame(region: page, insets: EdgeInsets(top: 0, leading: 0, bottom: 14, trailing: 0), margin: PeekMetrics.duoMargin)
    #expect(card == CGRect(x: 19, y: 71, width: 631, height: 844))
    #expect(page.contains(card))
  }

  @Test func `an empty region gives an empty card`() {
    #expect(PeekMetrics.cardFrame(region: .zero, insets: EdgeInsets(), margin: PeekMetrics.margin) == .zero)
    let squeezed = PeekMetrics.cardFrame(region: CGRect(x: 0, y: 0, width: 10, height: 10), insets: EdgeInsets(), margin: PeekMetrics.margin)
    #expect(squeezed.width == 0)
    #expect(squeezed.height == 0)
  }

  @Test func `the card corner is concentric with the display and never sharper than a card`() {
    #expect(PeekMetrics.corner(outer: 55, margin: 12) == 43)
    #expect(PeekMetrics.corner(outer: nil, margin: 12) == Radius.card)
    #expect(PeekMetrics.corner(outer: Radius.card, margin: 8) == Radius.card)
  }

  @Test func `a pull down far enough or fast enough closes the peek and an upward pull never does`() {
    #expect(PeekMetrics.dismisses(translation: 121, velocity: 0))
    #expect(!PeekMetrics.dismisses(translation: 80, velocity: 0))
    #expect(PeekMetrics.dismisses(translation: 80, velocity: 600))
    #expect(!PeekMetrics.dismisses(translation: -200, velocity: 3000))
    #expect(!PeekMetrics.dismisses(translation: 0, velocity: 3000))
  }

  @Test func `upward pulls resist and the scrim thins as the card comes down`() {
    #expect(PeekMetrics.follow(-200, height: 700) > -200)
    #expect(PeekMetrics.follow(-200, height: 700) < 0)
    #expect(PeekMetrics.follow(150, height: 700) == 150)
    #expect(PeekMetrics.scrim(dragged: 0, height: 700) == PeekMetrics.scrimOpacity)
    #expect(PeekMetrics.scrim(dragged: 350, height: 700) == PeekMetrics.scrimOpacity / 2)
    #expect(PeekMetrics.scrim(dragged: 2000, height: 700) == 0)
    #expect(PeekMetrics.scrim(dragged: -50, height: 700) == PeekMetrics.scrimOpacity)
  }
}
