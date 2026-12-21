import ArdiaDesign
import ArdiaShell
import CoreGraphics

@MainActor
public final class DeckStackDriver {
  enum Mode: Equatable {
    case idle
    case scroll(start: CGFloat)
    case lift(id: String)
    case space
  }

  static let catchSpeed: Double = 1

  private(set) var mode: Mode = .idle
  private(set) var swallowsTap = false
  private var focused = 0
  private var holding = false
  private var movedAt: Double?
  private let now: () -> Double

  public init(now: @escaping () -> Double = { MediaClock.now() }) {
    self.now = now
  }

  func shouldBegin(at point: CGPoint, deck: DeckModel, geometry: DeckGeometry) -> Bool {
    point.y < geometry.bandExclusionY && (!deck.tabs.isEmpty || deck.canPageSpaces)
  }

  func press(at point: CGPoint?, deck: DeckModel, geometry: DeckGeometry) {
    guard let point, mode == .idle else {
      deck.press(nil)
      if point == nil, mode == .idle, holding { letGo(deck) }
      return
    }
    swallowsTap = grab(deck)
    guard !swallowsTap else {
      deck.press(nil)
      return
    }
    let scroll = CGFloat(deck.scroll.value)
    let tabs = deck.tabs
    guard geometry.closeIndex(at: point, count: tabs.count, scroll: scroll, offset: deck.gapOffset(at:)) == nil,
          let index = geometry.cardIndex(at: point, count: tabs.count, scroll: scroll, offset: deck.gapOffset(at:)) else {
      deck.press(nil)
      return
    }
    deck.press(tabs[index].id)
  }

  private func grab(_ deck: DeckModel) -> Bool {
    guard deck.scroll.isAnimating else { return false }
    let speed = abs(deck.scroll.velocity)
    deck.scroll.stop()
    holding = true
    return speed > Self.catchSpeed
  }

  private func letGo(_ deck: DeckModel) {
    holding = false
    let rest = DeckGeometry.focusedIndex(scroll: CGFloat(deck.scroll.value), count: deck.tabs.count)
    guard Double(rest) != deck.scroll.value else { return }
    deck.scroll.animate(to: Double(rest), velocity: 0, token: Motion.glide)
  }

  func handle(_ event: DeckPanEvent, deck: DeckModel, geometry: DeckGeometry, reduceMotion: Bool) {
    if event.phase == .began {
      deck.press(nil)
      deck.uncoverMenu()
    }
    switch event.phase {
    case .began:
      begin(event, deck: deck, geometry: geometry)
    case .changed:
      change(event, deck: deck, geometry: geometry)
    case .ended:
      end(event, deck: deck, geometry: geometry, reduceMotion: reduceMotion)
    case .cancelled:
      cancel(deck: deck, geometry: geometry, reduceMotion: reduceMotion)
    }
  }

  private func begin(_ event: DeckPanEvent, deck: DeckModel, geometry: DeckGeometry) {
    holding = false
    let scroll = CGFloat(deck.scroll.stop())
    let direction = Self.direction(of: event)
    let dx = direction.width
    let dy = direction.height
    let card = geometry.cardIndex(at: event.start, count: deck.tabs.count, scroll: scroll, offset: deck.gapOffset(at:))
    if let card, abs(dy) > abs(dx), dy < 0 {
      let id = deck.tabs[card].id
      mode = .lift(id: id)
      deck.beginLift(id)
      deck.updateLift(event.translation.height, velocity: event.velocity.height, cardHeight: geometry.cardHeight)
      return
    }
    if card == nil, deck.canPageSpaces, abs(dx) > abs(dy) {
      mode = .space
      letGo(deck)
      deck.beginSpacePaging()
      deck.updateSpacePaging(dx: event.translation.width, width: geometry.width)
      return
    }
    guard !deck.tabs.isEmpty else {
      mode = .idle
      return
    }
    focused = deck.focusedIndex
    deck.app.haptics.prepare(.selection)
    movedAt = nil
    mode = .scroll(start: DeckGeometry.unrubberBand(scroll, count: deck.tabs.count) + event.translation.width / geometry.spacing)
    change(event, deck: deck, geometry: geometry)
  }

  static func direction(of event: DeckPanEvent) -> CGSize {
    let moved = abs(event.translation.width) + abs(event.translation.height)
    return moved >= 1 ? event.translation : event.velocity
  }

  private func change(_ event: DeckPanEvent, deck: DeckModel, geometry: DeckGeometry) {
    switch mode {
    case .idle:
      return
    case .scroll(let start):
      let value = geometry.scrollDuringDrag(start: start, dx: event.translation.width, count: deck.tabs.count)
      if Double(value) != deck.scroll.value { movedAt = now() }
      deck.scroll.set(Double(value))
      let now = deck.focusedIndex
      if now != focused {
        focused = now
        deck.app.haptics.play(.selection)
      }
    case .lift:
      deck.updateLift(event.translation.height, velocity: event.velocity.height, cardHeight: geometry.cardHeight)
    case .space:
      deck.updateSpacePaging(dx: event.translation.width, width: geometry.width)
    }
  }

  private func end(_ event: DeckPanEvent, deck: DeckModel, geometry: DeckGeometry, reduceMotion: Bool) {
    defer { mode = .idle }
    switch mode {
    case .idle:
      return
    case .scroll:
      let scroll = CGFloat(deck.scroll.value)
      let velocity = event.velocity.width * DeckGeometry.rubberSlope(scroll, count: deck.tabs.count)
      let target = Double(geometry.settleTarget(scroll: scroll, velocity: velocity, count: deck.tabs.count))
      let carried = Double(-velocity / geometry.spacing)
      let token = Motion.glide.momentum(carried, from: Double(scroll), to: target, restSpeed: DeckGeometry.Paging.restSpeed)
      deck.scroll.land(to: target, velocity: carried, token: token, reduceMotion: reduceMotion, since: movedAt)
      movedAt = nil
    case .lift:
      deck.endLift(dy: event.translation.height, velocity: event.velocity.height, geometry: geometry, reduceMotion: reduceMotion)
      if !deck.scroll.isAnimating { letGo(deck) }
    case .space:
      deck.endSpacePaging(dx: event.translation.width, velocity: event.velocity.width, width: geometry.width, reduceMotion: reduceMotion)
    }
  }

  private func cancel(deck: DeckModel, geometry: DeckGeometry, reduceMotion: Bool) {
    let cancelled = DeckPanEvent(phase: .ended, start: .zero, translation: .zero, velocity: .zero)
    switch mode {
    case .space:
      deck.cancelSpacePaging()
      mode = .idle
    case .lift:
      deck.endLift(dy: 0, velocity: 0, geometry: geometry, reduceMotion: reduceMotion)
      if !deck.scroll.isAnimating { letGo(deck) }
      mode = .idle
    default:
      end(cancelled, deck: deck, geometry: geometry, reduceMotion: reduceMotion)
    }
  }
}
