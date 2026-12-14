import ArdiaDesign
import CoreGraphics
import Observation

@Observable
public final class DeckPullTransition: DeckTransition {
  public private(set) var phase: DeckTransitionPhase = .idle
  public private(set) var isArmed = false
  private var basePose: DeckTransitionPose?
  let animator: SpringAnimator
  let rise: SpringAnimator
  @ObservationIgnored private var target: DeckPull.Target?
  @ObservationIgnored private var travelLead: CGFloat = 0
  @ObservationIgnored var cardFrameFor: (String) -> CGRect? = { _ in nil } {
    didSet { retarget() }
  }
  @ObservationIgnored var screen: CGSize = .zero
  @ObservationIgnored var screenCorner: CGFloat = 0
  @ObservationIgnored public var reduceMotion = false

  public init(now: @escaping () -> Double = { MediaClock.now() }) {
    animator = SpringAnimator(0, scale: 0.01, now: now)
    rise = SpringAnimator(0, scale: 1, now: now)
  }

  public var progress: CGFloat { CGFloat(animator.value) }

  public var pose: DeckTransitionPose? {
    guard let basePose else { return nil }
    let lift = CGFloat(rise.value)
    guard lift != 0 else { return basePose }
    return DeckTransitionPose(
      pageFrame: basePose.pageFrame,
      cardFrame: basePose.cardFrame.offsetBy(dx: 0, dy: -lift),
      pageCorner: basePose.pageCorner,
      cardCorner: basePose.cardCorner
    )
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
    if !caught {
      animator.set(0)
      rise.set(0)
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
    let lands = DeckPullDecision.lands(travel: total, velocityY: velocity, wasArmed: isArmed)
    let speed = Double(DeckPull.speed(velocityY: velocity, pull: target.pull))
    let riseSpeed = -Double(velocity) * (rise.value > 0 ? 1 : 0)
    isArmed = false
    travelLead = 0
    if reduceMotion {
      rise.ease(to: 0, duration: Motion.fadeDuration)
    } else {
      rise.animate(to: 0, velocity: Motion.handoff.landingVelocity(riseSpeed, from: rise.value, to: 0), token: Motion.handoff)
    }
    if lands {
      phase = .landingInDeck(tabID: id)
      if reduceMotion {
        animator.ease(to: 1, duration: Motion.fadeDuration) { [weak self] in self?.finish() }
      } else {
        let carried = Motion.handoff.landingVelocity(speed, from: animator.value, to: 1)
        animator.animate(to: 1, velocity: carried, token: Motion.handoff) { [weak self] in self?.finish() }
      }
      return .deck
    }
    phase = .returningToPage(tabID: id)
    if reduceMotion {
      animator.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finish() }
    } else {
      let carried = Motion.handoff.landingVelocity(speed, from: animator.value, to: 0)
      animator.animate(to: 0, velocity: carried, token: Motion.handoff) { [weak self] in self?.finish() }
    }
    return .page
  }

  public func hurryLanding() {
    guard case .landingInDeck = phase else { return }
    animator.animate(to: 1, token: Motion.press) { [weak self] in self?.finish() }
    rise.animate(to: 0, token: Motion.press)
  }

  public func cancelPull() {
    guard case .pulling(let id) = phase else { return }
    phase = .returningToPage(tabID: id)
    isArmed = false
    travelLead = 0
    if reduceMotion {
      rise.ease(to: 0, duration: Motion.fadeDuration)
      animator.ease(to: 0, duration: Motion.fadeDuration) { [weak self] in self?.finish() }
    } else {
      rise.animate(to: 0, velocity: 0, token: Motion.handoff)
      animator.animate(to: 0, velocity: 0, token: Motion.handoff) { [weak self] in self?.finish() }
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
    animator.set(start)
    rise.set(lift)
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
    phase = .idle
    isArmed = false
    basePose = nil
    target = nil
    travelLead = 0
  }

  private func aim(tabID: String, pageFrame: CGRect, pageCorner: CGFloat) {
    let screenSize = screen == .zero ? pageFrame.size : screen
    let card = cardFrameFor(tabID) ?? fallbackCard(in: screenSize)
    let scale = pageFrame.width > 0 ? card.width / pageFrame.width : 1
    let target = DeckPull.Target(screen: screenSize, card: card, corner: DeckGeometry.Arc.cardCorner * scale, screenCorner: pageCorner)
    self.target = target
    basePose = DeckTransitionPose(pageFrame: pageFrame, cardFrame: card, pageCorner: pageCorner, cardCorner: target.corner)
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
