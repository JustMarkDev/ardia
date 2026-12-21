import ArdiaDesign
import CoreGraphics
import Observation

@Observable
public final class DeckPullTransition: DeckTransition {
  public private(set) var phase: DeckTransitionPhase = .idle
  public private(set) var isArmed = false
  public private(set) var barHanded = false
  private var basePose: DeckTransitionPose?
  let animator: SpringAnimator
  let rise: SpringAnimator
  let reveal: SpringAnimator
  let drift: SpringAnimator
  let hold: SpringAnimator
  let press: SpringAnimator
  @ObservationIgnored private var holdCarry: CGFloat = 0
  @ObservationIgnored private var driftBase: CGFloat = 0
  @ObservationIgnored private var driftVelocity: CGFloat = 0
  @ObservationIgnored private var openingDone: (() -> Void)?
  @ObservationIgnored private var target: DeckPull.Target?
  @ObservationIgnored private var travelLead: CGFloat = 0
  @ObservationIgnored private var pauseAnchor: CGFloat = 0
  @ObservationIgnored private var pauseArmed = false
  @ObservationIgnored private var pauseTimer: Task<Void, Never>?
  @ObservationIgnored var cardFrameFor: (String) -> CGRect? = { _ in nil } {
    didSet { retarget() }
  }
  @ObservationIgnored var coversFor: (String) -> [DeckTransitionCover] = { _ in [] }
  @ObservationIgnored var slotFor: (String) -> CGRect? = { _ in nil }
  @ObservationIgnored var screen: CGSize = .zero
  @ObservationIgnored var screenCorner: CGFloat = 0
  @ObservationIgnored public var reduceMotion = false
  @ObservationIgnored var barTop: CGFloat = 0 {
    didSet { refreshBar() }
  }
  @ObservationIgnored var spacesInBar: () -> Bool = { false }

  public init(now: @escaping () -> Double = { MediaClock.now() }) {
    let progressScale = 0.0003 / SpringValue.restDistance
    animator = SpringAnimator(0, scale: progressScale, now: now)
    rise = SpringAnimator(0, scale: SpringAnimator.pointScale, now: now)
    reveal = SpringAnimator(1, scale: progressScale, now: now)
    drift = SpringAnimator(0, scale: SpringAnimator.pointScale, now: now)
    hold = SpringAnimator(0, scale: SpringAnimator.pointScale, now: now)
    press = SpringAnimator(1, scale: progressScale, now: now)
    animator.onValue = { [weak self] _ in self?.refreshBar() }
    rise.onValue = { [weak self] _ in self?.refreshBar() }
    hold.onValue = { [weak self] _ in self?.refreshBar() }
  }

  public var progress: CGFloat { min(max(CGFloat(animator.value), 0), 1) }

  private var lift: CGFloat {
    CGFloat(rise.value) + max(CGFloat(animator.value) - 1, 0) * (target?.reach ?? 0)
  }

  @ObservationIgnored private var restingCovers: [DeckTransitionCover] = []

  public var covers: [DeckTransitionCover] {
    let resting: [DeckTransitionCover]
    switch phase {
    case .idle: return []
    case .pulling(let id), .landingInDeck(let id), .returningToPage(let id): resting = coversFor(id)
    case .openingCard: resting = restingCovers
    }
    guard !resting.isEmpty else { return [] }
    let slide = DeckPull.coverSlide(progress: progress, width: screen.width)
    return resting.map { DeckTransitionCover(frame: $0.frame.offsetBy(dx: slide, dy: 0), corner: $0.corner) }
  }

  private var landingSlot: CGRect? {
    guard case .landingInDeck(let id) = phase else { return nil }
    return slotFor(id)
  }

  public var pose: DeckTransitionPose? {
    guard let basePose else { return nil }
    let card = landingSlot ?? basePose.cardFrame
    let lift = self.lift
    let dx = CGFloat(drift.value)
    let dy = CGFloat(hold.value)
    let pressed = CGFloat(press.value)
    guard lift != 0 || dx != 0 || dy != 0 || pressed != 1 || card != basePose.cardFrame else { return basePose }
    return DeckTransitionPose(
      pageFrame: basePose.pageFrame.offsetBy(dx: dx, dy: dy),
      cardFrame: DeckPull.pressed(card, scale: pressed).offsetBy(dx: dx, dy: dy - lift),
      pageCorner: basePose.pageCorner,
      cardCorner: basePose.cardCorner
    )
  }

  public var bar: DeckPullBarState? {
    guard let lift = barLift else { return nil }
    return DeckPullBarState(lift: lift, handed: barHanded, spaces: spacesInBar())
  }

  private var barLift: CGFloat? {
    switch phase {
    case .pulling, .landingInDeck, .returningToPage:
      guard let target else { return nil }
      return DeckPull.barLift(progress: progress, reach: target.reach, rise: lift) - CGFloat(hold.value)
    case .idle, .openingCard:
      return nil
    }
  }

  public var tuckReveal: CGFloat? {
    switch phase {
    case .pulling, .landingInDeck, .returningToPage: CGFloat(reveal.value)
    case .idle, .openingCard: nil
    }
  }

  public var tabID: String? {
    switch phase {
    case .idle: nil
    case .pulling(let id), .landingInDeck(let id), .returningToPage(let id), .openingCard(let id): id
    }
  }

  public func beginPull(tabID: String, pageFrame: CGRect, pageCorner: CGFloat) {
    if case .openingCard(let opening) = phase {
      guard opening == tabID else { return }
      let handOff = openingDone
      openingDone = nil
      handOff?()
    }
    let caught = self.tabID == tabID && basePose != nil
    let held = caught ? animator.stop() : 0
    let lifted = caught ? rise.stop() : 0
    reveal.stop()
    driftBase = caught ? CGFloat(drift.stop()) : 0
    driftVelocity = 0
    let heldOffset = caught ? CGFloat(hold.stop()) : 0
    if !caught {
      drift.set(0)
      hold.set(0)
      barHanded = false
      animator.set(0)
      reveal.set(0)
      aim(tabID: tabID, pageFrame: pageFrame, pageCorner: pageCorner)
    } else if target == nil, let basePose {
      target = DeckPull.Target(screen: basePose.pageFrame.size, card: basePose.cardFrame, corner: basePose.cardCorner, screenCorner: basePose.pageCorner)
    }
    if lifted == 0 || reduceMotion {
      rise.set(0)
    } else {
      rise.animate(to: 0, token: DeckPull.follow) { [weak self] in self?.finishWhenSettled() }
    }
    travelLead = target.map { DeckPull.travel(forShrink: CGFloat(held), pull: $0.pull) } ?? 0
    holdCarry = heldOffset - (target.map { DeckPull.hold(travel: travelLead, target: $0) } ?? 0)
    isArmed = DeckPullDecision.isArmed(travel: travelLead, wasArmed: false)
    if caught { revealNeighbours(isArmed) }
    phase = .pulling(tabID: tabID)
    pauseArmed = false
    pauseAnchor = travelLead
    schedulePause()
  }

  public func updatePull(travel: CGFloat, velocity: CGFloat) {
    guard case .pulling = phase, let target else { return }
    let total = travel + travelLead
    follow(Double(DeckPull.shrink(travel: total, pull: target.pull)))
    hold.set(Double(DeckPull.hold(travel: total, target: target) + holdCarry))
    let crossesPause = total >= DeckPullDecision.pauseTravel && pauseAnchor < DeckPullDecision.pauseTravel
    if abs(total - pauseAnchor) > DeckPullDecision.pauseSlop || crossesPause {
      pauseAnchor = total
      schedulePause()
    }
    let armed = DeckPullDecision.isArmed(travel: total, wasArmed: isArmed, paused: pauseArmed)
    if !armed { pauseArmed = false }
    setArmed(armed)
  }

  func pullPaused() {
    guard case .pulling = phase, DeckPullDecision.pauseArms(travel: pauseAnchor) else { return }
    pauseArmed = true
    setArmed(true)
  }

  private func schedulePause() {
    pauseTimer?.cancel()
    pauseTimer = Task { [weak self] in
      try? await Task.sleep(for: DeckPullDecision.pauseHold)
      guard !Task.isCancelled else { return }
      self?.pullPaused()
    }
  }

  private func stopPause() {
    pauseTimer?.cancel()
    pauseTimer = nil
    pauseArmed = false
  }

  private func setArmed(_ armed: Bool) {
    guard armed != isArmed else { return }
    isArmed = armed
    revealNeighbours(armed)
  }

  private func revealNeighbours(_ shown: Bool) {
    if reduceMotion {
      reveal.ease(to: shown ? 1 : 0, duration: Motion.fadeDuration)
    } else {
      reveal.animate(to: shown ? 1 : 0, velocity: 0, token: shown ? DeckPull.land : DeckPull.back)
    }
  }

  private func follow(_ shrink: Double) {
    animator.set(shrink)
  }

  public func updateDrift(_ dx: CGFloat, velocity: CGFloat) {
    guard case .pulling = phase else { return }
    driftVelocity = velocity.isFinite ? velocity : 0
    drift.set(Double(driftBase + dx))
  }

  private func settleHold(velocity: CGFloat, since released: Double? = nil) {
    holdCarry = 0
    guard hold.value != 0 else { return }
    let finger = velocity.isFinite ? velocity : 0
    let toward = hold.value < 0 ? max(finger, 0) : min(finger, 0)
    let speed = min(max(toward, -DeckPull.holdRelease), DeckPull.holdRelease)
    hold.land(to: 0, velocity: Double(speed), token: DeckPull.settle, reduceMotion: reduceMotion, since: released) { [weak self] in self?.finishWhenSettled() }
  }

  private func settleDrift(token: SpringToken, since released: Double? = nil) {
    guard drift.value != 0 || driftVelocity != 0 else {
      drift.set(0)
      return
    }
    drift.land(to: 0, velocity: Double(driftVelocity), token: token, reduceMotion: reduceMotion, since: released) { [weak self] in self?.finishWhenSettled() }
    driftVelocity = 0
  }

  @discardableResult
  public func endPull(travel: CGFloat, velocity: CGFloat) -> DeckTransitionOutcome {
    guard case .pulling(let id) = phase, let target else { return .page }
    let total = travel + travelLead
    let armed = DeckPullDecision.isArmed(travel: total, wasArmed: isArmed, paused: pauseArmed)
    let lands = DeckPullDecision.releaseLands(travel: total, velocityY: velocity, armed: armed)
    stopPause()
    let shown = CGFloat(animator.presented)
    let speed = DeckPull.speed(velocityY: velocity, pull: target.pull) * DeckPull.resistance(shrink: shown)
    isArmed = false
    travelLead = 0
    if lands {
      phase = .landingInDeck(tabID: id)
      let released = SpringAnimator.releasedNow
      settleDrift(token: DeckPull.land, since: released)
      settleHold(velocity: velocity, since: released)
      if reduceMotion {
        reveal.ease(to: 1, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
        animator.ease(to: 1, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
      } else {
        reveal.animate(to: 1, velocity: 0, token: DeckPull.land, since: released) { [weak self] in self?.finishWhenSettled() }
        let carried = DeckPull.landingVelocity(shrink: shown, velocity: speed)
        animator.animate(to: 1, velocity: Double(carried), token: DeckPull.land, since: released) { [weak self] in self?.finishWhenSettled() }
      }
      return .deck
    }
    returnToPage(id: id, speed: speed, since: SpringAnimator.releasedNow)
    settleHold(velocity: velocity, since: SpringAnimator.releasedNow)
    return .page
  }

  public func hurryLanding() {
    guard case .landingInDeck = phase else { return }
    reveal.animate(to: 1, velocity: 0, token: DeckPull.hurry) { [weak self] in self?.finishWhenSettled() }
    animator.animate(to: 1, velocity: 0, token: DeckPull.hurry) { [weak self] in self?.finishWhenSettled() }
  }

  public func cancelPull() {
    guard case .pulling(let id) = phase else { return }
    stopPause()
    returnToPage(id: id, speed: 0)
    settleHold(velocity: 0)
  }

  private func returnToPage(id: String, speed: CGFloat, since released: Double? = nil) {
    phase = .returningToPage(tabID: id)
    isArmed = false
    travelLead = 0
    settleDrift(token: DeckPull.back, since: released)
    if reduceMotion {
      reveal.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
      animator.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
    } else {
      reveal.animate(to: 0, velocity: 0, token: DeckPull.back, since: released) { [weak self] in self?.finishWhenSettled() }
      animator.animate(to: 0, velocity: Double(speed), token: DeckPull.back, since: released) { [weak self] in self?.finishWhenSettled() }
    }
  }

  public func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat) {
    openCard(tabID: tabID, cardFrame: cardFrame, cardCorner: cardCorner, completion: nil)
  }

  public func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat, completion: (() -> Void)?) {
    openCard(tabID: tabID, cardFrame: cardFrame, cardCorner: cardCorner, covers: [], completion: completion)
  }

  public func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat, covers: [DeckTransitionCover], completion: (() -> Void)?) {
    openCard(tabID: tabID, cardFrame: cardFrame, cardCorner: cardCorner, covers: covers, pressed: 1, completion: completion)
  }

  public func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat, covers: [DeckTransitionCover], pressed: CGFloat, completion: (() -> Void)?) {
    restingCovers = covers.filter { $0.frame.intersects(cardFrame) }
    let page = CGRect(origin: .zero, size: screen == .zero ? cardFrame.size : screen)
    let continuing = self.tabID == tabID && phase != .idle
    let reach = target?.reach ?? 0
    let moving = continuing ? animator.velocity : 0
    let stopped = continuing ? animator.stop() : 1
    let over = max(stopped - 1, 0)
    let start = stopped - over
    let carried = over > 0 ? 0 : continuing ? moving : -DeckPull.openLaunch
    let lift = (continuing ? CGFloat(rise.stop()) : 0) + CGFloat(over) * reach
    let liftSpeed = over > 0 ? moving * Double(reach) : 0
    basePose = DeckTransitionPose(pageFrame: page, cardFrame: cardFrame, pageCorner: screenCorner, cardCorner: cardCorner)
    target = nil
    travelLead = 0
    isArmed = false
    phase = .openingCard(tabID: tabID)
    barHanded = false
    animator.set(start)
    rise.set(Double(lift))
    reveal.set(1)
    press.set(continuing ? press.value : Double(pressed))
    openingDone = completion
    let done: () -> Void = { [weak self] in
      let handOff = self?.openingDone
      self?.openingDone = nil
      handOff?()
      self?.finish()
    }
    if drift.value != 0 { drift.land(to: 0, velocity: drift.velocity, token: DeckPull.open, reduceMotion: reduceMotion) }
    if hold.value != 0 { hold.land(to: 0, velocity: hold.velocity, token: DeckPull.open, reduceMotion: reduceMotion) }
    rise.land(to: 0, velocity: liftSpeed, token: DeckPull.open, reduceMotion: reduceMotion)
    if press.value != 1 { press.land(to: 1, velocity: 0, token: DeckPull.open, reduceMotion: reduceMotion) { [weak self] in self?.finishWhenSettled() } }
    animator.land(to: 0, velocity: carried, token: DeckPull.open, reduceMotion: reduceMotion, completion: done)
  }

  public func finish() {
    animator.stop()
    rise.set(0)
    press.set(1)
    drift.set(0)
    hold.set(0)
    holdCarry = 0
    driftBase = 0
    driftVelocity = 0
    reveal.set(1)
    phase = .idle
    barHanded = false
    isArmed = false
    basePose = nil
    target = nil
    travelLead = 0
    restingCovers = []
  }

  private func finishWhenSettled() {
    switch phase {
    case .landingInDeck, .returningToPage: break
    case .idle, .pulling, .openingCard: return
    }
    guard !animator.isAnimating, !rise.isAnimating, !reveal.isAnimating, !drift.isAnimating, !hold.isAnimating, !press.isAnimating else { return }
    finish()
  }

  private func refreshBar() {
    let handed = barTop > 0 && (barLift.map { DeckPullBar.clears(lift: $0, barTop: barTop, cleared: barHanded) } ?? false)
    if handed != barHanded { barHanded = handed }
  }

  private func aim(tabID: String, pageFrame: CGRect, pageCorner: CGFloat) {
    let screenSize = screen == .zero ? pageFrame.size : screen
    let card = cardFrameFor(tabID) ?? fallbackCard(in: screenSize)
    let target = DeckPull.Target(screen: screenSize, card: card, corner: DeckGeometry.Arc.cardCorner, screenCorner: pageCorner)
    self.target = target
    basePose = DeckTransitionPose(pageFrame: pageFrame, cardFrame: card, pageCorner: pageCorner, cardCorner: target.corner)
    refreshBar()
  }

  private func retarget() {
    guard let id = tabID, let basePose else { return }
    switch phase {
    case .pulling, .landingInDeck:
      aim(tabID: id, pageFrame: basePose.pageFrame, pageCorner: basePose.pageCorner)
    case .idle, .returningToPage, .openingCard:
      break
    }
  }

  private func fallbackCard(in screen: CGSize) -> CGRect {
    let geometry = DeckGeometry(screen: screen, safeTop: 0)
    return geometry.cardFrame(0)
  }
}
