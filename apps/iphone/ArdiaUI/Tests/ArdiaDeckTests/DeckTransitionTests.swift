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
    transition.updatePull(travel: 48, velocity: -1400)
    #expect(!transition.isArmed)
    #expect(transition.endPull(travel: 48, velocity: -1400) == .deck)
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

  @Test func `a pull arms at 96 points and disarms only after falling back past the hysteresis`() {
    var now = ContinuousClock.now
    let haptics = Haptics(now: { now }, recordsPlayed: true)
    var threshold = HapticThreshold()
    haptics.begin(&threshold)
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    for travel in [CGFloat(20), 101, 91, 76, 106, 136] {
      transition.updatePull(travel: travel, velocity: 0)
      haptics.track(&threshold, armed: transition.isArmed)
      now += .milliseconds(100)
    }
    let outcome = transition.endPull(travel: 160, velocity: 0)
    haptics.end(&threshold, committed: outcome == .deck)
    #expect(outcome == .deck)
    #expect(haptics.played == [.thresholdArm, .thresholdDisarm, .thresholdArm])
  }

  @Test func `pausing partway up arms the pull like the home gesture, and falling back near the bottom disarms it`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 20, velocity: 0)
    transition.pullPaused()
    #expect(!transition.isArmed)
    transition.updatePull(travel: 50, velocity: 0)
    transition.pullPaused()
    #expect(transition.isArmed)
    transition.updatePull(travel: 30, velocity: 0)
    #expect(transition.isArmed)
    transition.updatePull(travel: 20, velocity: 0)
    #expect(!transition.isArmed)
    transition.updatePull(travel: 50, velocity: 0)
    #expect(!transition.isArmed)
    transition.pullPaused()
    #expect(transition.endPull(travel: 50, velocity: 60) == .deck)
  }

  @Test func `a pause-armed pull still goes back to the page when flicked down`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 60, velocity: 0)
    transition.pullPaused()
    #expect(transition.endPull(travel: 60, velocity: 300) == .page)
  }

  @Test func `the other tabs slide out from behind the page when the pull arms and tuck back when it disarms`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 60, velocity: 0)
    #expect(transition.reveal.target == 0)
    transition.updatePull(travel: 130, velocity: 0)
    #expect(transition.isArmed)
    #expect(transition.reveal.target == 1)
    transition.updatePull(travel: 80, velocity: 0)
    #expect(!transition.isArmed)
    #expect(transition.reveal.target == 0)
  }

  @Test func `tabs lying over an opening tab stay over it while they slide away`() throws {
    let (opening, clock) = Self.following()
    opening.finish()
    let tapped = CGRect(x: 20, y: 163, width: 263.3, height: 572.5)
    let over = DeckTransitionCover(frame: CGRect(x: 69, y: 163, width: 263.3, height: 572.5), corner: 30)
    let apart = DeckTransitionCover(frame: CGRect(x: 600, y: 163, width: 263.3, height: 572.5), corner: 30)
    opening.openCard(tabID: "b", cardFrame: tapped, cardCorner: 30, covers: [over, apart], completion: nil)
    #expect(opening.covers == [over])
    var last = over.frame.minX
    while opening.phase != .idle {
      clock.now += 1.0 / 60
      opening.animator.tick()
      opening.rise.tick()
      guard opening.phase != .idle else { break }
      let cover = try #require(opening.covers.first)
      #expect(cover.frame.minX >= last)
      #expect(abs(cover.frame.minX - (over.frame.minX + DeckPull.coverSlide(progress: opening.progress, width: 402))) < 0.001)
      last = cover.frame.minX
    }
    #expect(opening.covers.isEmpty)
  }

  @Test func `a page pulled down under the tabs that covered it lands with them sliding back over it`() throws {
    let (pulling, clock) = Self.following()
    pulling.finish()
    let over = DeckTransitionCover(frame: CGRect(x: 120, y: 163, width: 263.3, height: 572.5), corner: 30)
    pulling.coversFor = { _ in [over] }
    pulling.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    pulling.updatePull(travel: 0, velocity: 0)
    #expect(try #require(pulling.covers.first).frame.minX == over.frame.minX + 402)
    pulling.updatePull(travel: 297, velocity: 0)
    #expect(pulling.endPull(travel: 297, velocity: 0) == .deck)
    while pulling.phase != .idle {
      clock.now += 1.0 / 60
      pulling.animator.tick()
      pulling.reveal.tick()
      pulling.hold.tick()
    }
    #expect(pulling.covers.isEmpty)
    pulling.coversFor = { _ in [] }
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

  @Test func `the bar lifts with the finger, and the deck takes it once the lift clears the bar`() {
    transition.barTop = 70
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 26, velocity: 0)
    #expect(abs((transition.bar?.lift ?? 0) - 26) < 0.001)
    #expect(abs((transition.bar?.glyphs ?? 0) - 0.5) < 0.001)
    #expect(transition.bar?.handed == false)
    transition.updatePull(travel: 75, velocity: 0)
    #expect(transition.bar?.handed == true)
    transition.updatePull(travel: 67, velocity: 0)
    #expect(transition.bar?.handed == true)
    transition.updatePull(travel: 60, velocity: 0)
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

  @Test(arguments: [CGFloat(40), 100, 138])
  func `the page's bottom edge stays under the finger until it reaches its slot`(travel: CGFloat) throws {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: travel, velocity: 0)
    let pose = try #require(transition.pose)
    #expect(abs(pose.frame(at: transition.progress).maxY - (874 - travel)) < 0.5)
  }

  @Test func `past its slot the page keeps following the finger with growing resistance instead of stopping dead`() throws {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    var bottoms: [CGFloat] = []
    for travel in stride(from: CGFloat(150), through: 600, by: 30) {
      transition.updatePull(travel: travel, velocity: 0)
      let pose = try #require(transition.pose)
      bottoms.append(pose.frame(at: transition.progress).maxY)
    }
    #expect(zip(bottoms, bottoms.dropFirst()).allSatisfy { $1 < $0 })
    #expect(bottoms.allSatisfy { card.maxY - $0 < DeckPull.holdStretch })
  }

  @Test func `a fast flick up settles into the deck without first carrying the page higher`() {
    let (pulling, clock) = Self.following()
    pulling.updatePull(travel: 297, velocity: 0)
    let start = pulling.hold.value
    #expect(pulling.endPull(travel: 297, velocity: -2600) == .deck)
    var lowest = start
    for _ in 0..<90 {
      clock.now += 1.0 / 60
      pulling.animator.tick()
      pulling.rise.tick()
      pulling.reveal.tick()
      pulling.hold.tick()
      pulling.drift.tick()
      lowest = min(lowest, pulling.hold.value)
    }
    #expect(lowest >= start - 0.001)
    #expect(pulling.phase == .idle)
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

  @Test func `a held over pull shows the other tabs while held and settles once released`() {
    let clock = Mutex(0.0)
    let held = DeckPullTransition(now: { clock.withLock { $0 } })
    held.screen = CGSize(width: 402, height: 874)
    let card = card
    held.cardFrameFor = { _ in card }
    let tick = {
      held.animator.tick()
      held.rise.tick()
      held.reveal.tick()
      held.hold.tick()
    }
    held.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    held.updatePull(travel: 2000, velocity: 0)
    for _ in 0..<360 {
      clock.withLock { $0 += 1.0 / 120 }
      tick()
    }
    #expect(held.progress == 1)
    #expect(held.endPull(travel: 2000, velocity: 0) == .deck)
    clock.withLock { $0 += 0.016 }
    tick()
    #expect(held.phase == .landingInDeck(tabID: "a"))
    #expect((held.tuckReveal ?? 0) > 0.99)
    for _ in 0..<360 {
      clock.withLock { $0 += 1.0 / 120 }
      tick()
    }
    #expect(held.phase == .idle)
  }

  @Test func `the page under covering tabs shows only inside the covering cards`() {
    #expect(DeckPull.underlay(covers: []) == nil)
    let near = DeckTransitionCover(frame: CGRect(x: 200, y: 160, width: 263, height: 520), corner: 30)
    let far = DeckTransitionCover(frame: CGRect(x: 300, y: 160, width: 263, height: 520), corner: 30)
    #expect(DeckPull.underlay(covers: [near, far]) == CGRect(x: 200, y: 160, width: 363, height: 520))
  }

  @Test func `a landing page follows its slot when the deck scrolls under it`() {
    var slot = card
    transition.slotFor = { _ in slot }
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 200, velocity: 0)
    slot = card.offsetBy(dx: 120, dy: 0)
    #expect(transition.pose?.cardFrame.minX == card.minX)
    transition.endPull(travel: 200, velocity: 0)
    #expect(transition.pose?.cardFrame.minX == slot.minX)
    let cover = DeckTransitionCover(frame: slot.offsetBy(dx: 200, dy: 0), corner: 30)
    transition.coversFor = { _ in [cover] }
    #expect(transition.covers.map(\.frame.minX) == [cover.frame.minX + DeckPull.coverSlide(progress: transition.progress, width: 402)])
  }

  @Test func `the bar stays with the page until the deck reports the bar's real height`() {
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.updatePull(travel: 40, velocity: 0)
    #expect(transition.bar?.handed == false)
    transition.barTop = 30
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
    #expect(clock.now <= 0.66)
    #expect(opening.phase == .idle && completions == 1)
  }

  @Test func `a tapped card is already on its way to the page on the first frame`() {
    let clock = PullClock()
    let opening = DeckPullTransition { clock.now }
    opening.screen = CGSize(width: 402, height: 874)
    opening.openCard(tabID: "a", cardFrame: card, cardCorner: 20)
    clock.now = 1.0 / 120
    opening.animator.tick()
    #expect(opening.progress < 0.97)
  }

  @Test func `a tab that is still opening can be caught by a swipe up and carried back into the deck`() {
    let clock = PullClock()
    let opening = DeckPullTransition { clock.now }
    opening.screen = CGSize(width: 402, height: 874)
    opening.cardFrameFor = { [card] _ in card }
    var completions = 0
    opening.openCard(tabID: "a", cardFrame: card, cardCorner: 20) { completions += 1 }
    for frame in 1...6 {
      clock.now = Double(frame) / 60
      opening.animator.tick()
    }
    let caught = opening.progress
    #expect(caught > 0.1 && caught < 0.9)

    opening.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    #expect(opening.phase == .pulling(tabID: "a"))
    #expect(completions == 1)
    #expect(abs(opening.progress - caught) < 0.01)
    opening.updatePull(travel: 0, velocity: 0)
    #expect(abs(opening.progress - caught) < 0.01)
    #expect(opening.endPull(travel: 0, velocity: -900) == .deck)
    #expect(completions == 1)
  }

  @Test(arguments: [false, true])
  func `the page follows the finger sideways one to one and springs home with the release velocity`(lands: Bool) {
    let clock = PullClock()
    let pulling = DeckPullTransition { clock.now }
    pulling.screen = CGSize(width: 402, height: 874)
    pulling.cardFrameFor = { [card] _ in card }
    pulling.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    pulling.updatePull(travel: 60, velocity: 0)
    pulling.updateDrift(-48, velocity: -300)
    #expect(pulling.pose?.pageFrame.minX == -48)
    #expect(pulling.pose?.cardFrame.minX == card.minX - 48)
    pulling.endPull(travel: lands ? 200 : 10, velocity: lands ? -600 : 400)
    #expect(pulling.drift.target == 0)
    let fromRest = SpringValue(from: -48, target: 0, velocity: 0, token: lands ? DeckPull.land : DeckPull.back)
    #expect(pulling.drift.value < -48 + fromRest.value(at: SpringAnimator.firstFrameLead) + 48)
    #expect(pulling.drift.velocity < fromRest.velocity(at: SpringAnimator.firstFrameLead))
    for frame in 1...120 {
      clock.now = Double(frame) / 60
      pulling.animator.tick()
      pulling.reveal.tick()
      pulling.drift.tick()
      pulling.hold.tick()
      pulling.rise.tick()
    }
    #expect(pulling.phase == .idle)
    #expect(pulling.drift.value == 0)
  }

  @Test func `a pressed card opens from the size it was pressed to and eases back out while it grows`() {
    let clock = PullClock()
    let opening = DeckPullTransition { clock.now }
    opening.screen = CGSize(width: 402, height: 874)
    opening.openCard(tabID: "a", cardFrame: card, cardCorner: 20, covers: [], pressed: 0.97, completion: nil)
    let first = opening.pose?.frame(at: opening.progress) ?? .zero
    let pressed = DeckPull.pressed(card, scale: 0.97)
    #expect(abs(first.width - pressed.width) < 0.001 && abs(first.midX - card.midX) < 0.001 && abs(first.midY - card.midY) < 0.001)
    var previous = opening.press.value
    for frame in 1...12 {
      clock.now = Double(frame) / 60
      opening.animator.tick()
      opening.rise.tick()
      opening.press.tick()
      guard opening.phase != .idle else { break }
      #expect(opening.press.value >= previous && opening.press.value <= 1)
      previous = opening.press.value
    }
  }

  @Test func `a pressed card caught while opening lands back at its resting size`() {
    let clock = PullClock()
    let opening = DeckPullTransition { clock.now }
    opening.screen = CGSize(width: 402, height: 874)
    opening.cardFrameFor = { [card] _ in card }
    opening.openCard(tabID: "a", cardFrame: card, cardCorner: 20, covers: [], pressed: 0.97, completion: nil)
    for frame in 1...4 {
      clock.now = Double(frame) / 60
      opening.animator.tick()
      opening.press.tick()
    }
    let before = opening.pose?.frame(at: opening.progress) ?? .zero
    opening.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    let after = opening.pose?.frame(at: opening.progress) ?? .zero
    #expect(abs(before.width - after.width) < 0.01 && abs(before.minY - after.minY) < 0.01)
    opening.endPull(travel: 0, velocity: -900)
    var last = after
    for frame in 5...240 {
      clock.now = Double(frame) / 60
      opening.animator.tick()
      opening.reveal.tick()
      opening.rise.tick()
      opening.hold.tick()
      opening.drift.tick()
      opening.press.tick()
      guard opening.phase != .idle, let pose = opening.pose else { break }
      last = pose.frame(at: opening.progress)
    }
    #expect(opening.phase == .idle)
    #expect(abs(last.width - card.width) < 0.5 && abs(last.minY - card.minY) < 0.5)
  }

  @Test func `finishing clears the pose`() {
    transition.openCard(tabID: "b", cardFrame: card, cardCorner: 20)
    #expect(transition.phase == .openingCard(tabID: "b"))
    #expect(transition.progress == 1)
    transition.finish()
    #expect(transition.phase == .idle)
    #expect(transition.pose == nil)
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

  @Test(arguments: [false, true])
  func `the page tracks the finger one to one while it is down`(reduceMotion: Bool) {
    let (transition, _) = Self.following()
    transition.reduceMotion = reduceMotion
    for travel in stride(from: CGFloat(0), through: 240, by: 12.5) {
      transition.updatePull(travel: travel, velocity: -1500)
      #expect(abs(transition.progress - min(DeckPull.shrink(travel: travel, pull: 874 * 0.34), 1)) < 0.0001)
    }
  }

}
