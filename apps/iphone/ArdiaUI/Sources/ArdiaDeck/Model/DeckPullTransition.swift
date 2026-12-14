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
  @ObservationIgnored private var target: DeckPull.Target?
  @ObservationIgnored private var travelLead: CGFloat = 0
  @ObservationIgnored var cardFrameFor: (String) -> CGRect? = { _ in nil } {
    didSet { retarget() }
  }
  @ObservationIgnored var screen: CGSize = .zero
  @ObservationIgnored var screenCorner: CGFloat = 0
  @ObservationIgnored public var reduceMotion = false
  @ObservationIgnored var barTop: CGFloat = 0 {
    didSet { refreshBar() }
  }
  @ObservationIgnored var spacesInBar: () -> Bool = { false }

  public init(now: @escaping () -> Double = { MediaClock.now() }) {
    animator = SpringAnimator(0, scale: 0.01, now: now)
    rise = SpringAnimator(0, scale: 1, now: now)
    reveal = SpringAnimator(1, scale: 0.01, now: now)
    animator.onValue = { [weak self] _ in self?.refreshBar() }
    rise.onValue = { [weak self] _ in self?.refreshBar() }
  }

  public var progress: CGFloat { min(max(CGFloat(animator.value), 0), 1) }

  private var lift: CGFloat {
    CGFloat(rise.value) + max(CGFloat(animator.value) - 1, 0) * (target?.reach ?? 0)
  }

  public var pose: DeckTransitionPose? {
    guard let basePose else { return nil }
    let lift = self.lift
    guard lift != 0 else { return basePose }
    return DeckTransitionPose(
      pageFrame: basePose.pageFrame,
      cardFrame: basePose.cardFrame.offsetBy(dx: 0, dy: -lift),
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
      return DeckPull.barLift(progress: progress, reach: target.reach, rise: lift)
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
    let caught = self.tabID == tabID && basePose != nil
    let held = caught ? animator.stop() : 0
    rise.stop()
    reveal.stop()
    if !caught {
      barHanded = false
      animator.set(0)
      rise.set(0)
      reveal.set(0)
      aim(tabID: tabID, pageFrame: pageFrame, pageCorner: pageCorner)
    } else if target == nil, let basePose {
      target = DeckPull.Target(screen: basePose.pageFrame.size, card: basePose.cardFrame, corner: basePose.cardCorner, screenCorner: basePose.pageCorner)
      animator.set(held)
    }
    travelLead = target.map { DeckPull.travel(forShrink: CGFloat(held), pull: $0.pull) } ?? 0
    isArmed = DeckPullDecision.isArmed(travel: travelLead, wasArmed: false)
    phase = .pulling(tabID: tabID)
  }

  public func updatePull(travel: CGFloat, velocity: CGFloat) {
    guard case .pulling = phase, let target else { return }
    let total = travel + travelLead
    let shrink = DeckPull.shrink(travel: total, pull: target.pull)
    follow(held: Double(min(shrink, 1)), lift: Double(DeckPull.rise(shrink: shrink, reach: target.reach)))
    let armed = DeckPullDecision.isArmed(travel: total, wasArmed: isArmed)
    if armed != isArmed { isArmed = armed }
  }

  private func follow(held: Double, lift: Double) {
    if reduceMotion {
      animator.set(held)
      rise.set(lift)
      return
    }
    animator.animate(to: held, token: DeckPull.follow)
    if lift != rise.target { rise.animate(to: lift, token: DeckPull.follow) }
  }

  @discardableResult
  public func endPull(travel: CGFloat, velocity: CGFloat) -> DeckTransitionOutcome {
    guard case .pulling(let id) = phase, let target else { return .page }
    let total = travel + travelLead
    let lands = DeckPullDecision.lands(travel: total, velocityY: velocity)
    let speed = DeckPull.speed(velocityY: velocity, pull: target.pull)
    isArmed = false
    travelLead = 0
    if lands {
      phase = .landingInDeck(tabID: id)
      if reduceMotion {
        rise.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
        reveal.ease(to: 1, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
        animator.ease(to: 1, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
      } else {
        let lifted = CGFloat(rise.presented) / max(target.reach, 1)
        let liftSpeed = lifted > 0 ? DeckPull.landingVelocity(shrink: 1 + lifted, velocity: speed) * target.reach : 0
        rise.animate(to: 0, velocity: Double(liftSpeed), token: DeckPull.land) { [weak self] in self?.finishWhenSettled() }
        reveal.animate(to: 1, velocity: 0, token: DeckPull.land) { [weak self] in self?.finishWhenSettled() }
        let carried = DeckPull.landingVelocity(shrink: CGFloat(animator.presented), velocity: speed)
        animator.animate(to: 1, velocity: Double(carried), token: DeckPull.land) { [weak self] in self?.finishWhenSettled() }
      }
      return .deck
    }
    returnToPage(id: id, speed: speed, reach: target.reach)
    return .page
  }

  public func hurryLanding() {
    guard case .landingInDeck = phase else { return }
    rise.animate(to: 0, velocity: 0, token: DeckPull.hurry) { [weak self] in self?.finishWhenSettled() }
    reveal.animate(to: 1, velocity: 0, token: DeckPull.hurry) { [weak self] in self?.finishWhenSettled() }
    animator.animate(to: 1, velocity: 0, token: DeckPull.hurry) { [weak self] in self?.finishWhenSettled() }
  }

  public func cancelPull() {
    guard case .pulling(let id) = phase else { return }
    returnToPage(id: id, speed: 0, reach: target?.reach ?? 0)
  }

  private func returnToPage(id: String, speed: CGFloat, reach: CGFloat) {
    phase = .returningToPage(tabID: id)
    isArmed = false
    travelLead = 0
    if reduceMotion {
      rise.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
      reveal.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
      animator.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finishWhenSettled() }
    } else {
      rise.animate(to: 0, velocity: rise.presented > 0 ? Double(speed * reach) : 0, token: DeckPull.back) { [weak self] in self?.finishWhenSettled() }
      reveal.animate(to: 0, velocity: 0, token: DeckPull.back) { [weak self] in self?.finishWhenSettled() }
      animator.animate(to: 0, velocity: Double(speed), token: DeckPull.back) { [weak self] in self?.finishWhenSettled() }
    }
  }

  public func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat) {
    openCard(tabID: tabID, cardFrame: cardFrame, cardCorner: cardCorner, completion: nil)
  }

  public func openCard(tabID: String, cardFrame: CGRect, cardCorner: CGFloat, completion: (() -> Void)?) {
    let page = CGRect(origin: .zero, size: screen == .zero ? cardFrame.size : screen)
    let continuing = self.tabID == tabID && phase != .idle
    let carried = continuing ? animator.velocity : 0
    let start = continuing ? animator.stop() : 1
    let lift = continuing ? rise.stop() : 0
    basePose = DeckTransitionPose(pageFrame: page, cardFrame: cardFrame, pageCorner: screenCorner, cardCorner: cardCorner)
    target = nil
    travelLead = 0
    isArmed = false
    phase = .openingCard(tabID: tabID)
    barHanded = false
    animator.set(start)
    rise.set(lift)
    reveal.set(1)
    let done: () -> Void = { [weak self] in
      completion?()
      self?.finish()
    }
    if reduceMotion {
      rise.ease(to: 0, duration: Motion.fadeDuration)
      animator.ease(to: 0, duration: Motion.fadeDuration, completion: done)
    } else {
      rise.animate(to: 0, token: Motion.layout)
      animator.animate(to: 0, velocity: Motion.layout.landingVelocity(carried, from: start, to: 0), token: Motion.layout, completion: done)
    }
  }

  public func finish() {
    animator.stop()
    rise.set(0)
    reveal.set(1)
    phase = .idle
    barHanded = false
    isArmed = false
    basePose = nil
    target = nil
    travelLead = 0
  }

  private func finishWhenSettled() {
    guard !animator.isAnimating, !rise.isAnimating, !reveal.isAnimating else { return }
    finish()
  }

  private func refreshBar() {
    let handed = barLift.map { DeckPullBar.clears(lift: $0, barTop: barTop, cleared: barHanded) } ?? false
    if handed != barHanded { barHanded = handed }
  }

  private func aim(tabID: String, pageFrame: CGRect, pageCorner: CGFloat) {
    let screenSize = screen == .zero ? pageFrame.size : screen
    let card = cardFrameFor(tabID) ?? fallbackCard(in: screenSize)
    let scale = pageFrame.width > 0 ? card.width / pageFrame.width : 1
    let target = DeckPull.Target(screen: screenSize, card: card, corner: DeckGeometry.Arc.cardCorner * scale, screenCorner: pageCorner)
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
