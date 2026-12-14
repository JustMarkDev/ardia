import ArdiaDesign
import CoreGraphics
import Testing
@testable import ArdiaDeck

struct DeckTransitionTests {
  let transition: DeckPullTransition
  let card = CGRect(x: 82, y: 163, width: 263.3, height: 572.5)

  init() {
    transition = DeckPullTransition()
    transition.screen = CGSize(width: 402, height: 874)
    transition.screenCorner = 62
    transition.reduceMotion = true
    let card = card
    transition.cardFrameFor = { _ in card }
  }

  @Test func `a pull follows the finger and lands in the deck`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    #expect(transition.phase == .pulling(tabID: "a"))
    transition.updatePull(travel: 100, velocity: -300)
    #expect(transition.progress > 0 && transition.progress < 1)
    let frame = transition.pose?.frame(at: transition.progress) ?? .zero
    #expect(frame.width < 402 && frame.width > card.width)
    #expect(transition.endPull(travel: 120, velocity: -300) == .deck)
    #expect(transition.phase == .landingInDeck(tabID: "a"))
  }

  @Test func `a short pull returns to the page`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 40, velocity: 0)
    #expect(transition.endPull(travel: 40, velocity: 0) == .page)
    #expect(transition.phase == .returningToPage(tabID: "a"))
  }

  @Test func `a fast flick lands even though the finger travelled little`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 30, velocity: -1400)
    #expect(!transition.isArmed)
    #expect(transition.endPull(travel: 30, velocity: -1400) == .deck)
    #expect(transition.phase == .landingInDeck(tabID: "a"))
  }

  @Test func `a cancelled pull returns to the page and ends idle`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 200, velocity: 0)
    #expect(transition.isArmed)
    transition.cancelPull()
    #expect(transition.phase == .returningToPage(tabID: "a"))
    #expect(!transition.isArmed)
    transition.updatePull(travel: 300, velocity: 0)
    #expect(transition.phase == .returningToPage(tabID: "a"))
    transition.finish()
    #expect(transition.phase == .idle)
    #expect(transition.pose == nil)
  }

  @Test func `a pull arms at 90 points and disarms only after falling back past the hysteresis`() {
    var now = ContinuousClock.now
    let haptics = Haptics(now: { now }, recordsPlayed: true)
    var threshold = HapticThreshold()
    haptics.begin(&threshold)
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    for travel in [CGFloat(20), 95, 85, 70, 100, 140] {
      transition.updatePull(travel: travel, velocity: 0)
      haptics.track(&threshold, armed: transition.isArmed)
      now += .milliseconds(100)
    }
    let outcome = transition.endPull(travel: 140, velocity: 0)
    haptics.end(&threshold, committed: outcome == .deck)
    #expect(outcome == .deck)
    #expect(haptics.played == [.thresholdArm, .thresholdDisarm, .thresholdArm])
  }

  @Test func `a new pull catches the page where the landing left it`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 150, velocity: 0)
    let held = transition.progress
    transition.endPull(travel: 150, velocity: 0)
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    #expect(transition.phase == .pulling(tabID: "a"))
    #expect(abs(transition.progress - held) < 0.05)
    transition.updatePull(travel: 0, velocity: 0)
    #expect(abs(transition.progress - held) < 0.05)
  }

  @Test func `opening a card the pull is landing on continues from where it is`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 150, velocity: 0)
    let held = transition.progress
    transition.endPull(travel: 150, velocity: 0)
    transition.openCard(tabID: "a", cardFrame: card, cardCorner: 20)
    #expect(transition.phase == .openingCard(tabID: "a"))
    #expect(abs(transition.progress - held) < 0.05)
  }

  @Test func `pulling past the card rises instead of shrinking further`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 2000, velocity: 0)
    #expect(transition.progress == 1)
    #expect((transition.pose?.cardFrame.minY ?? 0) < card.minY)
  }

  @Test func `the card corner scales with the card`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    let corner = transition.pose?.cardCorner ?? 0
    #expect(abs(corner - 20 * card.width / 402) < 0.001)
    #expect(transition.pose?.corner(at: 0) == 62)
  }

  @Test func `finishing clears the pose`() {
    transition.openCard(tabID: "b", cardFrame: card, cardCorner: 20)
    #expect(transition.phase == .openingCard(tabID: "b"))
    #expect(transition.progress == 1)
    transition.finish()
    #expect(transition.phase == .idle)
    #expect(transition.pose == nil)
  }

  final class PullClock {
    var now = 0.0
  }

  static func following() -> (DeckPullTransition, PullClock) {
    let clock = PullClock()
    let transition = DeckPullTransition { clock.now }
    transition.screen = CGSize(width: 402, height: 874)
    transition.screenCorner = 62
    let card = CGRect(x: 69, y: 163, width: 263.3, height: 572.5)
    transition.cardFrameFor = { _ in card }
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    return (transition, clock)
  }

  static func width(_ transition: DeckPullTransition) -> CGFloat {
    transition.pose?.frame(at: transition.progress).width ?? 0
  }

  @Test func `the page follows the finger with Expo's 0.12 second spring instead of tracking it directly`() {
    let (transition, clock) = Self.following()
    transition.updatePull(travel: 120, velocity: 0)
    #expect(transition.progress == 0)
    #expect(abs(transition.animator.target - 120 / (874 * 0.34)) < 0.0001)
    clock.now = DeckPull.followResponse
    transition.animator.tick()
    let caught = transition.progress
    #expect(caught > 0.5 * transition.animator.target && caught < transition.animator.target)
    clock.now = 1
    transition.animator.tick()
    #expect(abs(transition.progress - transition.animator.target) < 0.001)
  }

  @Test func `a quick 120 point pull leaves the page about 92.5 percent wide, like Expo`() {
    let (transition, clock) = Self.following()
    let speed = 1500.0
    let frame = 1.0 / 120
    var travel = 0.0
    var now = 0.0
    while travel < 120 {
      now += frame
      travel = min(travel + speed * frame, 120)
      clock.now = now
      transition.animator.tick()
      transition.updatePull(travel: travel, velocity: -speed)
    }
    let share = Self.width(transition) / 402
    #expect(share > 0.91 && share < 0.94)
    clock.now = now + 1
    transition.animator.tick()
    #expect(Self.width(transition) / 402 < share)
  }

  @Test func `Reduce Motion tracks the finger without the follow spring`() {
    let (transition, _) = Self.following()
    transition.reduceMotion = true
    transition.updatePull(travel: 120, velocity: 0)
    #expect(abs(transition.progress - 120 / (874 * 0.34)) < 0.0001)
  }
}
