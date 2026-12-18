import ArdiaDesign
import CoreGraphics
import Observation
import Synchronization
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

  @Test func `the pulled page lands on the deck card's own corner`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    let corner = transition.pose?.cardCorner ?? 0
    #expect(corner == DeckGeometry.Arc.cardCorner)
    #expect(transition.pose?.corner(at: 0) == corner)
  }

  @Test func `the page follows the finger with a spring instead of jumping to it`() {
    let follower = DeckPullTransition()
    follower.screen = CGSize(width: 402, height: 874)
    let card = card
    follower.cardFrameFor = { _ in card }
    follower.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    follower.updatePull(travel: 120, velocity: 0)
    #expect(follower.progress == 0)
    #expect(abs(follower.animator.target - Double(DeckPull.shrink(travel: 120, pull: 874 * DeckPull.travelShare))) < 0.0001)
    follower.finish()
  }

  @Test func `the bar lifts with the page, and the deck takes it once the lift clears the bar`() {
    transition.barTop = 70
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    let reach = 874 - card.maxY
    let pull = 874 * DeckPull.travelShare
    transition.updatePull(travel: pull * 26 / reach, velocity: 0)
    #expect(abs((transition.bar?.lift ?? 0) - 26) < 0.001)
    #expect(abs((transition.bar?.glyphs ?? 0) - 0.5) < 0.001)
    #expect(transition.bar?.handed == false)
    transition.updatePull(travel: pull * 75 / reach, velocity: 0)
    #expect(transition.bar?.handed == true)
    transition.updatePull(travel: pull * 67 / reach, velocity: 0)
    #expect(transition.bar?.handed == true)
    transition.updatePull(travel: pull * 60 / reach, velocity: 0)
    #expect(transition.bar?.handed == false)
    #expect(transition.tuckReveal == 0)
    transition.finish()
    #expect(transition.bar == nil)
    #expect(transition.tuckReveal == nil)
  }

  @Test func `a view that read the idle bar state hears the pull begin`() {
    let changed = Mutex(false)
    _ = withObservationTracking {
      transition.bar
    } onChange: {
      changed.withLock { $0 = true }
    }
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    #expect(changed.withLock { $0 })
  }

  @Test func `the bar lift is the page's displayed lift while it still shrinks and rises`() {
    let screen = CGRect(x: 0, y: 0, width: 402, height: 874)
    let reach = 874 - card.maxY
    for (progress, rise) in [(CGFloat(0.413), CGFloat(18.93)), (1, 30), (0.6, 0)] {
      let pose = DeckTransitionPose(pageFrame: screen, cardFrame: card.offsetBy(dx: 0, dy: -rise), pageCorner: 62, cardCorner: 20)
      let displayed = screen.maxY - pose.frame(at: progress).maxY
      #expect(abs(DeckPull.barLift(progress: progress, reach: reach, rise: rise) - displayed) < 0.001)
    }
  }

  @Test func `a held over pull released at rest finishes only after the other cards fan out`() {
    let clock = Mutex(0.0)
    let held = DeckPullTransition(now: { clock.withLock { $0 } })
    held.screen = CGSize(width: 402, height: 874)
    let card = card
    held.cardFrameFor = { _ in card }
    let tick = {
      held.animator.tick()
      held.rise.tick()
      held.reveal.tick()
    }
    held.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    held.updatePull(travel: 2000, velocity: 0)
    clock.withLock { $0 += 3 }
    tick()
    #expect(held.progress == 1)
    #expect(held.endPull(travel: 2000, velocity: 0) == .deck)
    clock.withLock { $0 += 0.016 }
    tick()
    #expect(held.phase == .landingInDeck(tabID: "a"))
    #expect((held.tuckReveal ?? 1) < 0.5)
    clock.withLock { $0 += 3 }
    tick()
    #expect(held.phase == .idle)
  }

  @Test func `the bar handoff is checked again once the deck sets the bar's real height`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    let reach = 874 - card.maxY
    transition.updatePull(travel: 874 * DeckPull.travelShare * 10 / reach, velocity: 0)
    #expect(transition.bar?.handed == true)
    transition.barTop = 70
    #expect(transition.bar?.handed == false)
  }

  @Test func `a fast downward release never grows the page past the screen`() {
    let clock = Mutex(0.0)
    let back = DeckPullTransition(now: { clock.withLock { $0 } })
    back.screen = CGSize(width: 402, height: 874)
    let card = card
    back.cardFrameFor = { _ in card }
    back.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    back.updatePull(travel: 40, velocity: 0)
    clock.withLock { $0 += 2 }
    back.animator.tick()
    back.rise.tick()
    #expect(back.endPull(travel: 40, velocity: 4000) == .page)
    clock.withLock { $0 += 0.057 }
    back.animator.tick()
    #expect(back.animator.value < 0)
    #expect(back.progress == 0)
    #expect((back.pose?.frame(at: back.progress).width ?? 0) <= 402)
  }

  @Test func `a landing that overshoots the card lifts the page instead of shrinking it past the card`() {
    let clock = Mutex(0.0)
    let land = DeckPullTransition(now: { clock.withLock { $0 } })
    land.screen = CGSize(width: 402, height: 874)
    let card = card
    land.cardFrameFor = { _ in card }
    land.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    land.updatePull(travel: 200, velocity: 0)
    clock.withLock { $0 += 2 }
    land.animator.tick()
    land.rise.tick()
    #expect(land.endPull(travel: 200, velocity: -6000) == .deck)
    var overshot = false
    for _ in 0..<60 {
      clock.withLock { $0 += 0.008 }
      land.animator.tick()
      land.rise.tick()
      land.reveal.tick()
      guard land.animator.value > 1, let pose = land.pose else { continue }
      overshot = true
      #expect(land.progress == 1)
      #expect(abs(pose.frame(at: land.progress).width - card.width) < 0.001)
      #expect(pose.cardFrame.minY < card.minY)
    }
    #expect(overshot)
  }

  @Test(arguments: [60, 120])
  func `opening a card ends as soon as the remaining travel is subpixel`(fps: Int) {
    let clock = PullClock()
    let opening = DeckPullTransition { clock.now }
    opening.screen = CGSize(width: 402, height: 874)
    var completions = 0
    opening.openCard(tabID: "a", cardFrame: card, cardCorner: 20) { completions += 1 }
    var previous = opening.progress
    for frame in 1...fps {
      clock.now = Double(frame) / Double(fps)
      opening.animator.tick()
      opening.rise.tick()
      #expect((0...previous).contains(opening.progress))
      if opening.phase == .idle { break }
      previous = opening.progress
    }
    #expect(previous > 0 && previous * opening.screen.height < 0.33)
    #expect(clock.now <= 0.36)
    #expect(opening.phase == .idle && completions == 1)
  }

  @Test func `finishing clears the pose`() {
    transition.openCard(tabID: "b", cardFrame: card, cardCorner: 20)
    #expect(transition.phase == .openingCard(tabID: "b"))
    #expect(transition.progress == 1)
    transition.finish()
    #expect(transition.phase == .idle)
    #expect(transition.pose == nil)
  }

  @Test func `pulling while a card is opening never re-opens the deck`() {
    let clock = PullClock()
    let opening = DeckPullTransition { clock.now }
    opening.screen = CGSize(width: 402, height: 874)
    opening.openCard(tabID: "a", cardFrame: card, cardCorner: 20)
    #expect(opening.phase == .openingCard(tabID: "a"))
    opening.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    #expect(opening.phase == .openingCard(tabID: "a"))
    #expect(opening.endPull(travel: 0, velocity: 0) == .page)
    #expect(opening.phase == .openingCard(tabID: "a"))
  }

  @Test func `catching a returning pull can still be cancelled cleanly`() {
    let (returning, _) = Self.following()
    returning.updatePull(travel: 40, velocity: 0)
    #expect(returning.endPull(travel: 40, velocity: 0) == .page)
    #expect(returning.phase == .returningToPage(tabID: "a"))
    returning.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    #expect(returning.phase == .pulling(tabID: "a"))
    returning.cancelPull()
    #expect(returning.phase == .returningToPage(tabID: "a"))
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
