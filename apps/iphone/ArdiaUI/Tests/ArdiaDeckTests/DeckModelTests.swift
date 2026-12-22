import ArdiaDesign
import ArdiaShell
import CoreGraphics
import Foundation
import Synchronization
import Testing
@testable import ArdiaDeck

struct DeckModelTests {
  static let work = DeckSpace(id: "work", name: "Work", symbol: "briefcase", look: SpaceLook(preset: .blue))
  static let home = DeckSpace(id: "home", name: "Home", symbol: "house", look: SpaceLook(preset: .plum))

  let app: AppModel
  let source: ShellDeckSource
  let deck: DeckModel

  init() {
    let counter = Mutex(0)
    let tabs = (1...5).map { CoreTab(id: "t\($0)", url: "https://example.com/\($0)", title: "Tab \($0)", isPrivate: false, lastActiveMs: Int64($0)) }
      + [CoreTab(id: "p1", url: "https://secret.example/", title: "Secret", isPrivate: true, lastActiveMs: 9)]
    let core = PreviewCoreServices(tabs: tabs, selectedId: "t3") {
      "new" + String(counter.withLock { value in
        value += 1
        return value
      })
    }
    app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    source = ShellDeckSource(model: app, spaces: [Self.home, Self.work], syncOn: true)
    deck = DeckModel(source: source, app: app)
    deck.enter(focusing: "t3")
  }

  @Test func `a failed routed move leaves the original Space selected`() {
    let controller = DeckController(app: app, source: source)
    controller.installSpaceRouting()
    #expect(!app.moveTabToSpace("missing", Self.work.id))
    #expect(controller.deck.snapshot.currentSpace?.id == Self.home.id)
    #expect(app.moveTabToSpace("t3", Self.work.id))
    #expect(controller.deck.snapshot.currentSpace?.id == Self.work.id)
    #expect(controller.deck.tabs.contains { $0.id == "t3" })
  }

  @Test func `the routing callback lets the deck go`() {
    weak var released: DeckController?
    do {
      let controller = DeckController(app: app, source: source)
      controller.installSpaceRouting()
      released = controller
    }
    #expect(released == nil)
    #expect(!app.moveTabToSpace("t3", Self.work.id))
  }

  @Test func `leaving a tab opened from beside the focused card lands with that tab in focus`() {
    deck.enter(focusing: "t5")
    #expect(deck.focusedTab?.id == "t5")
    #expect(deck.open(deck.tabs[3]))
    deck.enter(focusing: "t4")
    #expect(deck.focusedTab?.id == "t4")
    #expect(deck.scroll.value == 3)
    #expect(deck.open(deck.tabs[0]))
    deck.enter(focusing: "t2")
    #expect(deck.focusedTab?.id == "t2")
    deck.scroll.set(2.3)
    #expect(deck.open(deck.tabs[2]))
    deck.enter(focusing: "t3")
    #expect(deck.scroll.value == 2.3)
  }

  @Test func `flicking the first of two cards away closes it on release and settles the next card to the centre`() throws {
    let clock = Mutex(0.0)
    let core = PreviewCoreServices(
      tabs: [
        CoreTab(id: "a", url: "https://ardia.dev/", title: "Ardia", isPrivate: false, lastActiveMs: 1),
        CoreTab(id: "b", url: "https://developer.apple.com/", title: "Apple Developer", isPrivate: false, lastActiveMs: 2),
      ],
      selectedId: nil
    )
    let app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    let deck = DeckModel(source: ShellDeckSource(model: app), app: app) { clock.withLock { $0 } }
    deck.enter(focusing: nil)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    #expect(deck.focusedTab?.id == "a")
    let start = CGPoint(x: geometry.cardFrame(0).midX, y: geometry.cardFrame(0).midY)
    let flick = CGSize(width: 0, height: -1_600)
    driver.handle(DeckPanEvent(phase: .began, start: start, translation: CGSize(width: 0, height: -12), velocity: flick), deck: deck, geometry: geometry, reduceMotion: false)
    driver.handle(DeckPanEvent(phase: .ended, start: start, translation: CGSize(width: 0, height: -180), velocity: flick), deck: deck, geometry: geometry, reduceMotion: false)

    #expect(deck.tabs.map(\.id) == ["b"])
    let flight = try #require(deck.flights.first)
    #expect(flight.tab.id == "a")
    #expect(flight.offset.velocity < -1_000)
    #expect(deck.lifted == nil)
    #expect(app.toasts.current == nil)
    #expect(deck.scroll.target == 0)
    #expect(abs(0 - deck.scroll.value + deck.gapOffset(for: "b") - 1) < 0.001)

    for step in 1...120 {
      clock.withLock { $0 = Double(step) / 60 }
      flight.offset.tick()
      deck.scroll.tick()
      deck.gapClosing.tick()
    }
    #expect(deck.flights.isEmpty)
    #expect(deck.gapOffsets.isEmpty)
    #expect(abs(deck.scroll.value) < 0.001)
    #expect(abs(geometry.cardFrame(0 - CGFloat(deck.scroll.value)).midX - geometry.cardFrame(0).midX) < 0.5)
  }

  @Test(arguments: [false, true])
  func `the close button throws the card up and off the stack, or fades it with Reduce Motion`(reduceMotion: Bool) throws {
    let clock = Mutex(0.0)
    let core = PreviewCoreServices(
      tabs: [
        CoreTab(id: "a", url: "https://ardia.dev/", title: "Ardia", isPrivate: false, lastActiveMs: 1),
        CoreTab(id: "b", url: "https://developer.apple.com/", title: "Apple Developer", isPrivate: false, lastActiveMs: 2),
      ],
      selectedId: nil
    )
    let app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    let deck = DeckModel(source: ShellDeckSource(model: app), app: app) { clock.withLock { $0 } }
    deck.enter(focusing: nil)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)

    deck.throwAway("a", geometry: geometry, reduceMotion: reduceMotion)

    #expect(deck.tabs.map(\.id) == ["b"])
    guard !reduceMotion else {
      #expect(deck.flights.isEmpty)
      return
    }
    let flight = try #require(deck.flights.first)
    #expect(flight.tab.id == "a" && flight.offset.value == 0 && flight.offset.velocity < 0)
    for step in 1...120 {
      clock.withLock { $0 = Double(step) / 60 }
      flight.offset.tick()
      deck.scroll.tick()
      deck.gapClosing.tick()
    }
    #expect(deck.flights.isEmpty)
    #expect(abs(deck.scroll.value) < 0.001)
  }

  @Test(arguments: ["b", "a", "c"])
  func `closing a card moves only the cards on one side of the gap, one slot, and never jumps a card`(closed: String) {
    let clock = Mutex(0.0)
    let ids = ["a", "b", "c", "d"]
    let core = PreviewCoreServices(
      tabs: ids.enumerated().map { CoreTab(id: $1, url: "https://ardia.dev/\($1)", title: $1, isPrivate: false, lastActiveMs: Int64($0 + 1)) },
      selectedId: nil
    )
    let app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    let deck = DeckModel(source: ShellDeckSource(model: app), app: app) { clock.withLock { $0 } }
    deck.enter(focusing: "c")
    deck.scroll.set(Double(deck.tabs.firstIndex { $0.id == "c" } ?? 0))
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    func relatives() -> [String: CGFloat] {
      Dictionary(uniqueKeysWithValues: deck.tabs.enumerated().map { ($1.id, CGFloat($0) - CGFloat(deck.scroll.value) + deck.gapOffset(for: $1.id)) })
    }
    let before = relatives()

    deck.throwAway(closed, geometry: geometry, reduceMotion: false)

    let start = relatives()
    for (id, relative) in start { #expect(abs(relative - (before[id] ?? .nan)) < 0.001) }
    var moved: Set<String> = []
    for step in 1...120 {
      clock.withLock { $0 = Double(step) / 60 }
      deck.scroll.tick()
      deck.gapClosing.tick()
      for (id, relative) in relatives() where abs(relative - (start[id] ?? 0)) > 0.001 { moved.insert(id) }
    }
    let end = relatives()
    #expect(deck.gapOffsets.isEmpty)
    #expect(deck.focusedTab?.id == (closed == "c" ? "d" : "c"))
    #expect(end.values.allSatisfy { abs($0 - $0.rounded()) < 0.001 })
    let expectedMoved: [String: Set<String>] = ["c": ["d"], "b": ["a"], "a": []]
    #expect(moved == expectedMoved[closed])
  }

  @Test func `swiping away the front card lands on the card right behind it, one slot over`() {
    let clock = Mutex(0.0)
    let ids = ["a", "b", "c", "d", "e"]
    let core = PreviewCoreServices(
      tabs: ids.enumerated().map { CoreTab(id: $1, url: "https://ardia.dev/\($1)", title: $1, isPrivate: false, lastActiveMs: Int64($0 + 1)) },
      selectedId: nil
    )
    let app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    let deck = DeckModel(source: ShellDeckSource(model: app), app: app) { clock.withLock { $0 } }
    deck.enter(focusing: "e")
    deck.scroll.set(Double(deck.tabs.count - 1))
    let behind = deck.tabs[deck.tabs.count - 2].id
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    var lowest = deck.scroll.value

    deck.throwAway(deck.tabs[deck.tabs.count - 1].id, geometry: geometry, reduceMotion: false)

    for step in 1...120 {
      clock.withLock { $0 = Double(step) / 60 }
      deck.scroll.tick()
      deck.gapClosing.tick()
      lowest = min(lowest, deck.scroll.value)
    }
    #expect(deck.focusedTab?.id == behind)
    #expect(abs(deck.scroll.value - Double(deck.tabs.count - 1)) < 0.001)
    #expect(lowest > Double(deck.tabs.count - 1) - 0.001)
  }

  @Test func `touching a coasting deck stops it under the finger, swallows the tap and settles on lift`() {
    let clock = Mutex(0.0)
    let tabs = (1...8).map { CoreTab(id: "c\($0)", url: "https://example.com/\($0)", title: "Tab \($0)", isPrivate: false, lastActiveMs: Int64($0)) }
    let app = AppModel(core: PreviewCoreServices(tabs: tabs, selectedId: nil), haptics: Haptics(recordsPlayed: true))
    let deck = DeckModel(source: ShellDeckSource(model: app), app: app) { clock.withLock { $0 } }
    deck.enter(focusing: nil)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    deck.scroll.set(6)
    deck.scroll.animate(to: 0, velocity: -12, token: Motion.glide)
    clock.withLock { $0 = 0.05 }
    let touch = CGPoint(x: geometry.cardFrame(0).midX, y: geometry.cardFrame(0).midY)

    driver.press(at: touch, deck: deck, geometry: geometry)
    let caught = deck.scroll.value
    #expect(!deck.scroll.isAnimating)
    #expect(caught < 6 && caught > 0)
    #expect(driver.swallowsTap)
    #expect(deck.pressedID == nil)

    clock.withLock { $0 = 0.3 }
    #expect(deck.scroll.value == caught)
    driver.press(at: nil, deck: deck, geometry: geometry)
    #expect(deck.scroll.target == Double(DeckGeometry.focusedIndex(scroll: CGFloat(caught), count: 8)))

    clock.withLock { $0 = 5 }
    deck.scroll.tick()
    driver.press(at: touch, deck: deck, geometry: geometry)
    #expect(!driver.swallowsTap)
    #expect(deck.pressedID != nil)
  }

  @Test func `grabbing the deck while it springs back from the edge picks it up where it is`() {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    let start = CGPoint(x: geometry.width / 2, y: geometry.cardCenterY)
    deck.scroll.set(0)
    driver.handle(DeckPanEvent(phase: .began, start: start, translation: CGSize(width: 12, height: 0), velocity: CGSize(width: 300, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    driver.handle(DeckPanEvent(phase: .changed, start: start, translation: CGSize(width: 260, height: 0), velocity: CGSize(width: 300, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    let stretched = deck.scroll.value
    #expect(stretched < 0 && stretched > -1)
    driver.handle(DeckPanEvent(phase: .ended, start: start, translation: CGSize(width: 260, height: 0), velocity: CGSize(width: 300, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    #expect(deck.scroll.target == 0)
    #expect(deck.scroll.velocity > -300 / Double(geometry.spacing) * 0.5)

    let held = deck.scroll.stop()
    driver.handle(DeckPanEvent(phase: .began, start: start, translation: CGSize(width: 10, height: 0), velocity: CGSize(width: 50, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    #expect(abs(deck.scroll.value - held) < 1e-6)
    driver.handle(DeckPanEvent(phase: .changed, start: start, translation: CGSize(width: 20, height: 0), velocity: CGSize(width: 50, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    #expect(deck.scroll.value < held)
  }

  @Test func `an upward drag that begins with no translation lifts and closes the card`() throws {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    let focused = try #require(deck.focusedTab)
    let frame = geometry.cardFrame(CGFloat(deck.focusedIndex) - CGFloat(deck.scroll.value))
    let start = CGPoint(x: frame.midX, y: frame.midY)
    driver.handle(DeckPanEvent(phase: .began, start: start, translation: .zero, velocity: CGSize(width: 0, height: -1_400)), deck: deck, geometry: geometry, reduceMotion: true)
    #expect(deck.lifted?.id == focused.id)
    driver.handle(DeckPanEvent(phase: .changed, start: start, translation: CGSize(width: 0, height: -260), velocity: CGSize(width: 0, height: -1_400)), deck: deck, geometry: geometry, reduceMotion: true)
    driver.handle(DeckPanEvent(phase: .ended, start: start, translation: CGSize(width: 0, height: -380), velocity: CGSize(width: 0, height: -1_400)), deck: deck, geometry: geometry, reduceMotion: true)
    #expect(!deck.tabs.contains { $0.id == focused.id })
    #expect(app.toasts.current == nil)
    #expect(app.haptics.played.filter { $0 == .thresholdArm || $0 == .commit } == [.thresholdArm])
  }

  @Test func `a slow lift arms at a fifth of the card, disarms when lowered and springs back with the release velocity`() {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.beginLift("t3")
    deck.updateLift(-geometry.cardHeight / 2, velocity: -100, cardHeight: geometry.cardHeight)
    deck.updateLift(-40, velocity: 300, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -40, velocity: 300, geometry: geometry, reduceMotion: false)
    #expect(app.haptics.played == [.thresholdArm, .thresholdDisarm])
    #expect(deck.tabs.contains { $0.id == "t3" })
    #expect(deck.liftOffset.target == 0)
    #expect(deck.liftOffset.velocity > 0)
  }

  @Test(arguments: [false, true])
  func `throwing a lifted card back down cannot take it past home`(reduced: Bool) {
    var time = 0.0
    let deck = DeckModel(source: source, app: app) { time }
    deck.enter(focusing: "t3")
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.beginLift("t3")
    deck.updateLift(-20, velocity: 2000, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -20, velocity: 2000, geometry: geometry, reduceMotion: reduced)
    var offsets = [deck.liftOffset.value]
    for frame in 1...60 {
      time = Double(frame) / 120
      deck.liftOffset.tick()
      offsets.append(deck.liftOffset.value)
      if deck.lifted == nil { break }
    }
    #expect(offsets.max() == 0)
    #expect(zip(offsets, offsets.dropFirst()).allSatisfy { $0 <= $1 })
    #expect(deck.lifted == nil)
    if reduced { #expect(time <= Motion.fadeDuration) }
  }

  @Test func `a flick closes from a short lift, and an upward release past a third closes without a second haptic`() {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.beginLift("t3")
    deck.updateLift(-30, velocity: -900, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -30, velocity: -900, geometry: geometry, reduceMotion: true)
    #expect(!deck.tabs.contains { $0.id == "t3" })
    #expect(app.haptics.played == [.thresholdArm])
    deck.beginLift("t4")
    deck.endLift(dy: -geometry.cardHeight / 2, velocity: 0, geometry: geometry, reduceMotion: true)
    #expect(!deck.tabs.contains { $0.id == "t4" })
    #expect(app.haptics.played == [.thresholdArm, .commit])
  }

  @Test func `grabbing a card again while it springs back continues from where it is`() {
    let clock = Mutex(0.0)
    let deck = DeckModel(source: source, app: app) { clock.withLock { $0 } }
    deck.enter(focusing: "t3")
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.beginLift("t3")
    deck.updateLift(-90, velocity: 0, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -90, velocity: 0, geometry: geometry, reduceMotion: false)
    clock.withLock { $0 = 0.05 }
    deck.liftOffset.tick()
    let midFlight = deck.liftOffset.value
    #expect(midFlight < -10 && midFlight > -90)
    deck.beginLift("t3")
    #expect(deck.lifted?.id == "t3")
    deck.updateLift(0, velocity: 0, cardHeight: geometry.cardHeight)
    #expect(abs(deck.liftOffset.value - midFlight) < 0.001)
    deck.updateLift(-10, velocity: 0, cardHeight: geometry.cardHeight)
    #expect(abs(deck.liftOffset.value - (midFlight - 10)) < 0.001)
  }

  @Test func `lifting a second card while the first springs home lets the first finish its way down instead of snapping`() throws {
    let (deck, clock) = clockedDeck()
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.beginLift("t3")
    deck.updateLift(-90, velocity: 0, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -90, velocity: 0, geometry: geometry, reduceMotion: false)
    clock.now.withLock { $0 = 1.0 / 120 }
    deck.liftOffset.tick()
    let before = deck.lift(of: "t3")
    #expect(before < -10)

    deck.beginLift("t4")
    deck.updateLift(-20, velocity: 0, cardHeight: geometry.cardHeight)

    #expect(abs(deck.lift(of: "t3") - before) < 0.001)
    #expect(deck.lift(of: "t4") == -20)
    let lowered = try #require(deck.lowering["t3"])
    var lifts = [deck.lift(of: "t3")]
    for step in 2...120 {
      clock.now.withLock { $0 = Double(step) / 120 }
      lowered.tick()
      lifts.append(deck.lift(of: "t3"))
    }
    #expect(zip(lifts, lifts.dropFirst()).allSatisfy { $1 >= $0 - 0.001 && $1 - $0 < 12 })
    #expect(lifts.last == 0 && deck.lowering.isEmpty)
    #expect(deck.lift(of: "t4") == -20)
  }

  @Test(arguments: [false, true])
  func `a tab closed from outside the switcher or by keyboard slides the other cards over instead of jumping them`(keyboard: Bool) {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d", "e"], clock: clock)
    deck.enter(focusing: "c")
    deck.scroll.set(2)
    func relatives() -> [String: CGFloat] {
      Dictionary(uniqueKeysWithValues: deck.tabs.enumerated().map { ($1.id, CGFloat($0) - CGFloat(deck.scroll.value) + deck.gapOffset(for: $1.id)) })
    }
    let before = relatives()

    if keyboard {
      deck.close("b")
    } else {
      #expect(deck.source.perform(.close(ids: ["b"])))
      deck.refresh()
    }

    var previous = relatives()
    for (id, relative) in previous { #expect(abs(relative - (before[id] ?? .nan)) < 0.001) }
    for step in 1...120 {
      clock.now.withLock { $0 = Double(step) / 120 }
      deck.scroll.tick()
      deck.gapClosing.tick()
      let now = relatives()
      for (id, relative) in now { #expect(abs(relative - (previous[id] ?? .nan)) < 0.1) }
      previous = now
    }
    #expect(deck.gapOffsets.isEmpty)
    #expect(deck.focusedTab?.id == "c")
    #expect(previous == ["a": -1, "c": 0, "d": 1, "e": 2])
  }

  @Test func `paging spaces from a coasting stack still settles the stack on a card`() {
    let (deck, clock) = clockedDeck()
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    deck.scroll.set(4)
    deck.scroll.animate(to: 0, velocity: -12, token: Motion.glide)
    clock.now.withLock { $0 = 0.05 }
    deck.scroll.tick()
    let start = CGPoint(x: geometry.width / 2, y: 30)
    #expect(geometry.cardIndex(at: start, count: deck.tabs.count, scroll: CGFloat(deck.scroll.value)) == nil)

    driver.handle(DeckPanEvent(phase: .began, start: start, translation: CGSize(width: -14, height: 0), velocity: CGSize(width: -200, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    #expect(deck.isSpacePaging)
    driver.handle(DeckPanEvent(phase: .ended, start: start, translation: CGSize(width: -40, height: 0), velocity: .zero), deck: deck, geometry: geometry, reduceMotion: false)
    var time = 0.05
    while time < 3 {
      time += 1.0 / 120
      clock.now.withLock { [time] in $0 = time }
      deck.scroll.tick()
      deck.spaceShift.tick()
    }
    #expect(deck.snapshot.currentSpaceId == Self.home.id)
    #expect(abs(deck.scroll.value - deck.scroll.value.rounded()) < 0.001)
  }

  @Test func `a stack still settling when its space pages away keeps settling as it leaves instead of jumping to its card`() throws {
    let (deck, clock) = clockedDeck()
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    deck.scroll.set(4)
    deck.scroll.animate(to: 0, velocity: -12, token: Motion.glide)
    clock.now.withLock { $0 = 0.05 }
    deck.scroll.tick()
    let start = CGPoint(x: geometry.width / 2, y: 30)
    driver.handle(DeckPanEvent(phase: .began, start: start, translation: CGSize(width: -14, height: 0), velocity: CGSize(width: -900, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)
    clock.now.withLock { $0 = 0.05 + 1.0 / 120 }
    deck.scroll.tick()
    let drawn = deck.scroll.value
    #expect(deck.scroll.isAnimating && abs(drawn - deck.scroll.target) > 0.05)

    driver.handle(DeckPanEvent(phase: .ended, start: start, translation: CGSize(width: -300, height: 0), velocity: CGSize(width: -900, height: 0)), deck: deck, geometry: geometry, reduceMotion: false)

    #expect(deck.snapshot.currentSpaceId == Self.work.id)
    let home = try #require(deck.snapshot.spaces.firstIndex { $0.id == Self.home.id })
    var previous = Double(deck.restingScroll(inSpaceAt: home))
    #expect(abs(previous - drawn) < 0.02)
    let settling = try #require(deck.settlingSpace?.scroll)
    var time = 0.05 + 1.0 / 120
    while time < 2 {
      time += 1.0 / 120
      clock.now.withLock { [time] in $0 = time }
      settling.tick()
      let now = Double(deck.restingScroll(inSpaceAt: home))
      #expect(abs(now - previous) < 0.05)
      previous = now
    }
    #expect(deck.settlingSpace == nil)
    #expect(abs(previous - previous.rounded()) < 0.001)
  }

  @Test func `pressing marks one card and a lift clears it`() {
    deck.press("t3")
    #expect(deck.pressedID == "t3")
    deck.beginLift("t3")
    #expect(deck.pressedID == nil)
  }

  @Test func `entering focuses the selected tab on its side`() {
    #expect(deck.side == .normal)
    #expect(deck.tabs.map(\.id) == ["t1", "t2", "t3", "t4", "t5"])
    #expect(deck.focusedTab?.id == "t3")
  }

  @Test func `entering on an incognito tab switches to the incognito side`() {
    deck.enter(focusing: "p1")
    #expect(deck.side == .incognito)
    #expect(deck.tabs.map(\.id) == ["p1"])
  }

  @Test func `closing a tab keeps focus without a toast and Reopen Closed Tab restores it in place`() {
    deck.close("t2")
    #expect(deck.tabs.map(\.id) == ["t1", "t3", "t4", "t5"])
    #expect(deck.focusedTab?.id == "t3")
    #expect(app.toasts.current == nil)
    #expect(deck.snapshot.canReopen)
    deck.undoClose(refocus: nil)
    #expect(deck.tabs.count == 5)
    #expect(deck.tabs[1].title == "Tab 2")
    #expect(deck.tabs[1].url == "https://example.com/2")
  }

  @Test func `close all without incognito tabs confirms with an impact, shows no toast and reopens as one group`() {
    _ = source.perform(.closeAllPrivate)
    deck.refresh()
    deck.requestCloseAll()
    #expect(deck.confirmation == .closeAll(count: 5, includesIncognito: false))
    #expect(deck.confirmation?.message == nil)
    #expect(deck.tabs.count == 5)
    deck.confirm(.closeAll(count: 5, includesIncognito: false))
    #expect(app.haptics.played == [.impact])
    #expect(deck.tabs.isEmpty)
    #expect(app.toasts.current == nil)
    deck.undoClose(refocus: nil)
    #expect(deck.tabs.map(\.title) == ["Tab 1", "Tab 2", "Tab 3", "Tab 4", "Tab 5"])
  }

  @Test func `close all with incognito tabs asks first and counts both sides`() {
    deck.requestCloseAll()
    #expect(deck.confirmation == .closeAll(count: 6, includesIncognito: true))
    #expect(deck.confirmation?.title == "Close 6 Tabs?")
    #expect(deck.confirmation?.message == "Incognito tabs aren’t saved.")
    #expect(deck.confirmation?.button == "Close All Tabs")
    #expect(deck.tabs.count == 5)
    deck.confirm(.closeAll(count: 6, includesIncognito: true))
    #expect(deck.tabs.isEmpty)
    #expect(app.tabs.tabs.isEmpty)
  }

  @Test func `closing incognito tabs confirms with a lift haptic and offers no undo`() {
    deck.requestCloseIncognito()
    #expect(deck.confirmation == .closeIncognito)
    deck.confirm(.closeIncognito)
    #expect(!deck.hasIncognitoTabs)
    #expect(app.haptics.played.contains(.impact))
    #expect(app.toasts.current == nil)
  }

  @Test func `incognito closes leave no undo`() {
    deck.switchSide()
    deck.close("p1")
    #expect(deck.tabs.isEmpty)
    #expect(app.toasts.current == nil)
  }

  @Test func `moving to a space lands, toasts and undoes`() throws {
    let tab = try #require(deck.tabs.first { $0.id == "t4" })
    deck.moveToSpace(tab, to: Self.work)
    #expect(!deck.tabs.contains { $0.id == "t4" })
    #expect(app.haptics.played.contains(.commit))
    #expect(app.toasts.current?.title == "Moved to Work")
    #expect(deck.tabs(inSpaceAt: 1).map(\.id) == ["t4"])
    app.toasts.runAction()
    #expect(deck.tabs.contains { $0.id == "t4" })
  }

  @Test func `switching sides keeps each side's scroll`() {
    deck.scroll.set(1)
    deck.switchSide()
    #expect(deck.side == .incognito)
    #expect(deck.scroll.value == 0)
    deck.switchSide()
    #expect(deck.scroll.value == 1)
  }

  @Test func `searching filters by title or address and scrolls to the last result`() {
    deck.setQuery("tab 4")
    #expect(deck.tabs.map(\.id) == ["t4"])
    deck.setQuery("example.com/")
    #expect(deck.tabs.count == 5)
    #expect(deck.scroll.value == 4)
    #expect(!deck.canPageSpaces)
    deck.setQuery("")
    #expect(deck.canPageSpaces)
  }

  @Test func `incognito tabs match the word Incognito`() {
    deck.switchSide()
    deck.setQuery("incognito secret")
    #expect(deck.tabs.map(\.id) == ["p1"])
  }

  @Test func `reordering moves a tab before another`() {
    #expect(deck.move("t5", before: "t1"))
    #expect(deck.tabs.map(\.id) == ["t5", "t1", "t2", "t3", "t4"])
    deck.setQuery("Tab")
    #expect(!deck.move("t1", before: nil))
  }

  @Test func `a grid drag that ends off a tile puts the tab back where it started`() {
    deck.beginDrag("t2")
    #expect(deck.draggingID == "t2")
    #expect(deck.dragOver("t4"))
    #expect(deck.tabs.map(\.id) == ["t1", "t3", "t4", "t2", "t5"])
    #expect(deck.dragOver("t1"))
    #expect(deck.tabs.map(\.id) == ["t2", "t1", "t3", "t4", "t5"])
    deck.endDrag(landed: false)
    #expect(deck.draggingID == nil)
    #expect(deck.tabs.map(\.id) == ["t1", "t2", "t3", "t4", "t5"])
    #expect(app.haptics.played.first == .commit)
    #expect(app.haptics.played.contains(.selection))
    #expect(!app.haptics.played.contains(.snap))
  }

  @Test func `a grid drop keeps the new order and snaps`() {
    deck.beginDrag("t1")
    deck.dragOver("t3")
    deck.landDrag()
    deck.endDrag(landed: false)
    #expect(deck.tabs.map(\.id) == ["t2", "t3", "t1", "t4", "t5"])
    #expect(app.haptics.played.last == .snap)
    deck.beginDrag("t5")
    deck.dragOver("t4")
    deck.endDrag(landed: true)
    #expect(deck.tabs.map(\.id) == ["t2", "t3", "t1", "t5", "t4"])
  }

  @Test func `links dropped on the deck open as pages, but a tab dragged within the deck does not`() {
    let link = URL(string: "https://swift.org/")
    #expect(deck.openDropped(link.map { [$0] } ?? []))
    #expect(app.selectedTab?.url == "https://swift.org/")
    #expect(app.shell.surface == .browsing)
    deck.beginDrag("t1")
    #expect(!deck.openDropped(link.map { [$0] } ?? []))
  }

  @Test func `a long press that never drags leaves no drag behind`() {
    let link = URL(string: "https://swift.org/")
    deck.armDrag("t2")
    #expect(deck.draggingID == nil)
    #expect(app.haptics.played.isEmpty)
    #expect(!deck.openDropped(link.map { [$0] } ?? []))
    deck.disarmDrag()
    deck.beginArmedDrag()
    #expect(deck.draggingID == nil)
    #expect(deck.openDropped(link.map { [$0] } ?? []))
  }

  @Test func `an armed drag begins once its session starts, only once`() {
    deck.armDrag("t2")
    deck.beginArmedDrag()
    #expect(deck.draggingID == "t2")
    #expect(app.haptics.played == [.commit])
    deck.beginArmedDrag()
    #expect(app.haptics.played == [.commit])
    deck.endDrag(landed: false)
    #expect(deck.openDropped(URL(string: "https://swift.org/").map { [$0] } ?? []))
    deck.beginArmedDrag()
    #expect(deck.draggingID == nil)
  }

  @Test func `pinning to the Mac toggles the tab and toasts`() throws {
    let tab = try #require(deck.tabs.first { $0.id == "t2" })
    deck.togglePin(tab)
    #expect(deck.tabs.first { $0.id == "t2" }?.isPinned == true)
    #expect(app.toasts.current?.title == "Pinned to Mac")
    let pinned = try #require(deck.tabs.first { $0.id == "t2" })
    deck.togglePin(pinned)
    #expect(deck.tabs.first { $0.id == "t2" }?.isPinned == false)
    #expect(app.toasts.current?.title == "Unpinned from Mac")
  }

  @Test func `selecting a space swaps the cards and the look and remembers each space's scroll`() {
    deck.scroll.set(1)
    deck.selectSpace(Self.work)
    #expect(deck.tabs.isEmpty)
    #expect(app.spaceLook == Self.work.look)
    #expect(deck.restingScroll(inSpaceAt: 0) == 1)
    deck.selectSpace(Self.home)
    #expect(deck.scroll.value == 1)
    app.chosenLook = SpaceLook(preset: .green)
    deck.selectSpace(Self.work)
    #expect(app.spaceLook == SpaceLook(preset: .green) && app.syncedLook == Self.work.look)
  }

  private final class TestClock: Sendable {
    let now = Mutex(0.0)
  }

  @Test func `a card sliding into a closed gap is hit where it is drawn, and a page sliding away keeps its gap`() throws {
    let (deck, _) = clockedDeck()
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let focused = deck.focusedIndex
    let next = deck.tabs[focused + 1].id
    deck.throwAway(deck.tabs[focused].id, geometry: geometry, reduceMotion: false)
    let scroll = CGFloat(deck.scroll.value)
    let drawn = geometry.cardFrame(CGFloat(focused) - scroll + deck.gapOffset(at: focused))
    let hit = geometry.cardIndex(at: CGPoint(x: drawn.minX + 4, y: drawn.midY), count: deck.tabs.count, scroll: scroll, offset: deck.gapOffset(at:))
    #expect(hit.map { deck.tabs[$0].id } == next)

    deck.slideToSpace(Self.work, reduceMotion: false)
    let leaving = try #require(deck.leaving)
    #expect(abs((leaving.offsets[next] ?? 0) - 1) < 0.001)
    #expect(deck.gapOffsets.isEmpty)
  }

  @Test func `the close button still throws away a card springing back from a cancelled lift`() throws {
    let (deck, clock) = clockedDeck()
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let id = try #require(deck.focusedTab?.id)
    deck.beginLift(id)
    deck.updateLift(-40, velocity: 0, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -40, velocity: 0, geometry: geometry, reduceMotion: false)
    #expect(deck.liftedID == id)
    clock.now.withLock { $0 = 1.0 / 120 }
    deck.liftOffset.tick()
    let lift = deck.liftOffset.value

    deck.throwAway(id, geometry: geometry, reduceMotion: false)

    #expect(!deck.tabs.contains { $0.id == id })
    #expect(deck.liftedID == nil && deck.liftOffset.value == 0)
    let flight = try #require(deck.flights.first)
    #expect(flight.tab.id == id && abs(flight.offset.value - lift) < 0.001 && lift < 0)
  }

  private func lettered(_ ids: [String], clock: TestClock) -> DeckModel {
    let core = PreviewCoreServices(
      tabs: ids.enumerated().map { CoreTab(id: $1, url: "https://ardia.dev/\($1)", title: $1, isPrivate: false, lastActiveMs: Int64($0 + 1)) },
      selectedId: nil
    )
    let app = AppModel(core: core, haptics: Haptics(recordsPlayed: true))
    return DeckModel(source: ShellDeckSource(model: app), app: app) { clock.now.withLock { $0 } }
  }

  @Test func `a card released from a still hold eases out from the throw speed instead of snapping off in one frame`() throws {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c"], clock: clock)
    deck.enter(focusing: "b")
    deck.scroll.set(1)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.beginLift("b")
    deck.updateLift(-150, velocity: 0, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -150, velocity: 0, geometry: geometry, reduceMotion: false)

    let flight = try #require(deck.flights.first)
    #expect(flight.id == "b")
    var previous = flight.offset.value
    var steps: [Double] = []
    var gone: Double?
    for step in 1...60 {
      clock.now.withLock { $0 = Double(step) / 60 }
      flight.offset.tick()
      if deck.flights.isEmpty {
        gone = Double(step) / 60
        break
      }
      steps.append(previous - flight.offset.value)
      previous = flight.offset.value
    }
    let first = try #require(steps.first)
    #expect(first > 0 && first < 25)
    #expect(zip(steps, steps.dropFirst()).allSatisfy { $1 >= $0 - 0.01 })
    let leftAt = try #require(gone)
    #expect(leftAt < 0.4)
  }

  @Test func `the last card's title and close button leave with it from where they were drawn`() throws {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c"], clock: clock)
    deck.enter(focusing: "c")
    deck.scroll.set(2)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let drawn = geometry.cardPose(0, isLast: true)
    #expect(drawn.header != geometry.cardPose(0, isLast: false).header)

    deck.throwAway("c", geometry: geometry, reduceMotion: false)

    let flight = try #require(deck.flights.first)
    #expect(flight.isLast)
    #expect(geometry.cardPose(flight.relative, isLast: flight.isLast, lift: CGFloat(flight.offset.value)) == drawn)
  }

  @Test(arguments: [false, true])
  func `the card left last widens its title and close button as the closed card leaves instead of jumping`(flicked: Bool) throws {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c"], clock: clock)
    deck.enter(focusing: "b")
    deck.scroll.set(1)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    func header() -> DeckHeaderLayout {
      let index = deck.tabs.firstIndex { $0.id == "b" } ?? 0
      let relative = CGFloat(index) - CGFloat(deck.scroll.value) + deck.gapOffset(for: "b")
      return geometry.cardPose(relative, covers: deck.headerCovers(at: index), lift: deck.lift(of: "b")).header
    }
    var headers = [header()]
    if flicked {
      deck.beginLift("c")
      for step in 1...12 {
        deck.updateLift(-CGFloat(step) * 10, velocity: -1_200, cardHeight: geometry.cardHeight)
        headers.append(header())
      }
      deck.endLift(dy: -120, velocity: -1_200, geometry: geometry, reduceMotion: false)
    } else {
      deck.throwAway("c", geometry: geometry, reduceMotion: false)
    }
    headers.append(header())
    let flight = try #require(deck.flights.first)
    for step in 1...120 {
      clock.now.withLock { $0 = Double(step) / 120 }
      flight.offset.tick()
      deck.scroll.tick()
      deck.gapClosing.tick()
      headers.append(header())
    }
    #expect(zip(headers, headers.dropFirst()).allSatisfy { abs($1.available - $0.available) < abs($1.left - $0.left) + 6 })
    let relative = CGFloat(deck.tabs.firstIndex { $0.id == "b" } ?? 0) - CGFloat(deck.scroll.value)
    let idle = geometry.header(relative, isLast: true)
    #expect(abs((headers.last?.available ?? 0) - idle.available) < 0.5 && abs((headers.last?.left ?? 0) - idle.left) < 0.5)
  }

  @Test func `the cards in front of an opening card hold still where the page is cut around them, and move on if the open fails`() throws {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d", "e"], clock: clock)
    deck.enter(focusing: "b")
    deck.scroll.set(1)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.throwAway("c", geometry: geometry, reduceMotion: false)
    var time = 0.0
    func tick(until end: Double) {
      while time < end {
        time += 1.0 / 120
        clock.now.withLock { [time] in $0 = time }
        deck.scroll.tick()
        deck.gapClosing.tick()
        deck.liftOffset.tick()
        deck.lowering.values.forEach { $0.tick() }
        deck.flights.forEach { $0.offset.tick() }
      }
    }
    while deck.covers(over: "b", geometry: geometry).isEmpty, time < 1 { tick(until: time + 1.0 / 120) }
    deck.beginLift("d")
    deck.updateLift(-60, velocity: 0, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -60, velocity: 0, geometry: geometry, reduceMotion: false)
    tick(until: time + 2.0 / 120)
    #expect(deck.gapClosing.isAnimating && deck.gapOffset(for: "d") > 0.01 && deck.lift(of: "d") < -10)

    deck.holdStill()
    let cut = deck.covers(over: "b", geometry: geometry)
    #expect(cut.count == 1)
    tick(until: 0.6)

    let drawn = try #require(deck.cardFrame(of: "d", geometry: geometry))
    #expect(cut.first?.frame == drawn)
    #expect(deck.covers(over: "b", geometry: geometry) == cut)

    deck.resumeMotion()
    tick(until: 2)
    #expect(deck.gapOffsets.isEmpty && deck.lowering.isEmpty)
    #expect(deck.cardFrame(of: "d", geometry: geometry) == geometry.cardFrame(1))
  }

  @Test func `the page pulled into the deck is cut exactly around the cards drawn in front of it, from the first frame to the landing`() throws {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d"], clock: clock)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let transition = DeckPullTransition { clock.now.withLock { $0 } }
    transition.screen = CGSize(width: 402, height: 874)
    transition.beginPull(tabID: "b", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    transition.slotFor = { deck.cardFrame(of: $0, geometry: geometry) }
    transition.cardFrameFor = { id in
      deck.enter(focusing: id)
      return deck.cardFrame(of: id, geometry: geometry)
    }
    transition.coversFor = { deck.covers(over: $0, geometry: geometry) }
    func drawn() -> [DeckTransitionCover] {
      let pulled = deck.tabs.firstIndex { $0.id == "b" } ?? 0
      let shown = CGFloat(deck.scroll.value)
      return geometry.coverIndices(over: pulled, count: deck.tabs.count, scroll: shown, offset: deck.gapOffset(at:)).map { index in
        let relative = CGFloat(index) - shown + deck.gapOffset(at: index)
        let slide = DeckPull.coverSlide(progress: transition.progress, width: geometry.width)
        let pose = geometry.cardPose(relative, isLast: index == deck.tabs.count - 1, lift: deck.lift(of: deck.tabs[index].id), slide: slide)
        return DeckTransitionCover(frame: pose.frame, corner: geometry.cardCorner * pose.scale)
      }
    }
    func matches() -> Bool {
      let cut = transition.covers
      let shown = drawn()
      return !shown.isEmpty && cut.count == shown.count && zip(cut, shown).allSatisfy {
        abs($0.frame.minX - $1.frame.minX) < 0.01 && abs($0.frame.minY - $1.frame.minY) < 0.01
          && abs($0.frame.width - $1.frame.width) < 0.01 && abs($0.corner - $1.corner) < 0.01
      }
    }
    for step in 0...30 {
      transition.updatePull(travel: CGFloat(step) * 10, velocity: -300)
      #expect(matches())
    }
    #expect(transition.endPull(travel: 300, velocity: -300) == .deck)
    var time = 0.0
    while transition.phase != .idle, time < 3 {
      #expect(matches())
      time += 1.0 / 120
      clock.now.withLock { [time] in $0 = time }
      [transition.animator, transition.rise, transition.reveal, transition.drift, transition.hold, transition.press].forEach { $0.tick() }
    }
    #expect(transition.phase == .idle)
  }

  @Test func `pulling into grid layout targets the tab's grid tile frame instead of the centered stack card`() throws {
    let clock = TestClock()
    let deck = lettered(["a", "b"], clock: clock)
    deck.layout = .grid
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let grid = DeckGridLayout(geometry: geometry)
    let transition = DeckPullTransition { clock.now.withLock { $0 } }
    transition.screen = CGSize(width: 402, height: 874)
    transition.slotFor = { deck.cardFrame(of: $0, geometry: geometry) }
    transition.cardFrameFor = { id in
      deck.enter(focusing: id)
      return deck.cardFrame(of: id, geometry: geometry)
    }
    transition.coversFor = { deck.covers(over: $0, geometry: geometry) }
    transition.beginPull(tabID: "a", pageFrame: CGRect(x: 0, y: 0, width: 402, height: 874), pageCorner: 62)
    let expected = grid.faceFrame(at: 0, contentTop: grid.top, width: geometry.width)
    let aimed = try #require(transition.pose?.cardFrame)
    #expect(aimed == expected)
    #expect(aimed != geometry.cardFrame(0))
    #expect(transition.covers.isEmpty)

    deck.gridContentTop = grid.top - 40
    deck.gridScrollReady = true
    let scrolled = try #require(deck.cardFrame(of: "b", geometry: geometry))
    #expect(scrolled == grid.faceFrame(at: 1, contentTop: grid.top - 40, width: geometry.width))
  }

  @Test func `the cards on screen keep their identity by tab when a close shifts their places`() {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d"], clock: clock)
    deck.enter(focusing: "c")
    let before = Dictionary(uniqueKeysWithValues: deck.mountedCards(in: 0..<4).map { ($0.tab.id, $0.id) })
    deck.close("b")
    let after = deck.mountedCards(in: 0..<4)
    #expect(after.map(\.index) == [0, 1, 2])
    #expect(after.allSatisfy { before[$0.tab.id] == $0.id && $0.id == $0.tab.id })
  }

  @Test func `a held card presses in and lets go smoothly, and opens from the size it is drawn at`() {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c"], clock: clock)
    deck.enter(focusing: "b")
    #expect(deck.pressScale(of: "b", reduceMotion: false) == 1)
    deck.press("b")
    deck.holdPress("b")
    var scales = [deck.pressScale(of: "b", reduceMotion: false)]
    var time = 0.0
    func run(until end: Double) {
      while time < end {
        time += 1.0 / 120
        clock.now.withLock { [time] in $0 = time }
        deck.pressing.values.forEach { $0.tick() }
        scales.append(deck.pressScale(of: "b", reduceMotion: false))
      }
    }
    run(until: 0.5)
    #expect(abs(scales.last! - DeckModel.pressedScale) < 0.001)
    deck.press(nil)
    #expect(scales.last == deck.pressScale(of: "b", reduceMotion: false))
    run(until: 0.52)
    let opening = deck.pressScale(of: "b", reduceMotion: false)
    #expect(opening > DeckModel.pressedScale && opening < 1)
    run(until: 1.5)
    #expect(zip(scales, scales.dropFirst()).allSatisfy { abs($1 - $0) < 0.006 })
    #expect(scales.last == 1 && deck.pressing.isEmpty)
    #expect(deck.pressScale(of: "b", reduceMotion: true) == 1)
  }

  @Test func `a thrown card stays between the card it sat on and the card that covered it`() throws {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d"], clock: clock)
    deck.enter(focusing: "c")
    deck.scroll.set(2)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)

    deck.throwAway("b", geometry: geometry, reduceMotion: false)

    let flight = try #require(deck.flights.first)
    #expect(!flight.isLast)
    let below = Double(try #require(deck.tabs.firstIndex { $0.id == "a" }))
    let above = Double(try #require(deck.tabs.firstIndex { $0.id == "c" }))
    #expect(flight.zIndex > below && flight.zIndex < above)
  }

  @Test func `closing the next card while the last gap is still closing keeps the cards moving instead of stopping them`() {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d", "e"], clock: clock)
    deck.enter(focusing: "b")
    deck.scroll.set(1)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    deck.throwAway("b", geometry: geometry, reduceMotion: false)
    clock.now.withLock { $0 = 0.08 }
    deck.gapClosing.tick()
    let speed = { (id: String) -> Double in Double(deck.gapOffsets[id] ?? 0) * deck.gapClosing.velocity }
    let before = speed("d")
    #expect(before < 0)

    deck.throwAway("c", geometry: geometry, reduceMotion: false)

    #expect(abs(speed("d") - before) < 0.001)
  }

  @Test func `a lift that springs back after catching a moving stack settles the stack on a card`() {
    let clock = TestClock()
    let deck = lettered(["a", "b", "c", "d"], clock: clock)
    deck.enter(focusing: "d")
    deck.scroll.set(3)
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let driver = DeckStackDriver()
    deck.scroll.animate(to: 1, velocity: 0, token: Motion.layout)
    clock.now.withLock { $0 = 0.1 }
    deck.scroll.tick()
    let caught = deck.scroll.value
    let touch = CGPoint(x: geometry.cardFrame(1 - CGFloat(caught)).midX, y: geometry.cardFrame(0).midY)
    driver.press(at: touch, deck: deck, geometry: geometry)
    #expect(!deck.scroll.isAnimating)
    driver.handle(DeckPanEvent(phase: .began, start: touch, translation: CGSize(width: 0, height: -12), velocity: .zero), deck: deck, geometry: geometry, reduceMotion: false)
    driver.handle(DeckPanEvent(phase: .ended, start: touch, translation: CGSize(width: 0, height: -20), velocity: .zero), deck: deck, geometry: geometry, reduceMotion: false)

    #expect(deck.tabs.count == 4)
    #expect(deck.scroll.isAnimating)
    #expect(abs(deck.scroll.target - deck.scroll.target.rounded()) < 0.001)
  }

  private func clockedDeck() -> (DeckModel, TestClock) {
    let clock = TestClock()
    let deck = DeckModel(source: source, app: app) { clock.now.withLock { $0 } }
    deck.pageWidth = 402
    deck.enter(focusing: "t3")
    return (deck, clock)
  }

  private func advance(_ clock: TestClock, to time: Double, _ deck: DeckModel) {
    var now = clock.now.withLock { $0 }
    repeat {
      now = min(now + 1.0 / 120, time)
      clock.now.withLock { [now] in $0 = now }
      deck.spaceShift.tick()
    } while now < time
  }

  @Test func `picking the next space slides the old cards out to the left as the new ones come in from the right`() throws {
    let (deck, clock) = clockedDeck()
    let before = deck.tabs.map(\.id)
    deck.slideToSpace(Self.work, reduceMotion: false)
    #expect(deck.snapshot.currentSpaceId == "work")
    let leaving = try #require(deck.leaving)
    #expect(leaving.tabs.map(\.id) == before)
    #expect(leaving.placement == -1)
    #expect(deck.spaceShift.value == 402)
    #expect(deck.spaceShift.target == 0)
    advance(clock, to: 0.1, deck)
    #expect(deck.spaceShift.value > 0 && deck.spaceShift.value < 402)
    advance(clock, to: 3, deck)
    #expect(deck.leaving == nil)
    #expect(deck.spaceShift.value == 0)
  }

  @Test func `turning Incognito back off mid-slide turns the pages around where they are`() throws {
    let (deck, clock) = clockedDeck()
    deck.slideSide(reduceMotion: false)
    #expect(deck.side == .incognito)
    #expect(deck.leaving?.key.side == .normal)
    #expect(deck.leaving?.placement == 1)
    #expect(deck.spaceShift.value == -402)
    advance(clock, to: 0.08, deck)
    let shift = deck.spaceShift.value
    let velocity = deck.spaceShift.velocity
    deck.slideSide(reduceMotion: false)
    #expect(deck.side == .normal)
    let leaving = try #require(deck.leaving)
    #expect(leaving.key.side == .incognito)
    #expect(leaving.placement == -1)
    #expect(abs(deck.spaceShift.value - (shift + 402)) < 0.001)
    #expect(abs(deck.spaceShift.velocity - velocity) < 0.001)
    #expect(deck.spaceShift.target == 0)
  }

  @Test func `a finger catches a slide to the neighbouring space without the cards jumping`() {
    let (deck, clock) = clockedDeck()
    deck.slideToSpace(Self.work, reduceMotion: false)
    advance(clock, to: 0.08, deck)
    let shift = deck.spaceShift.value
    deck.beginSpacePaging()
    #expect(deck.leaving == nil)
    #expect(deck.isSpacePaging)
    #expect(deck.spaceShift.value == shift)
  }

  @Test func `with Reduce Motion, sides and spaces change in place without a slide`() {
    let (deck, _) = clockedDeck()
    deck.slideSide(reduceMotion: true)
    #expect(deck.side == .incognito)
    deck.slideSide(reduceMotion: true)
    deck.slideToSpace(Self.work, reduceMotion: true)
    #expect(deck.snapshot.currentSpaceId == "work")
    #expect(deck.leaving == nil)
    #expect(deck.spaceShift.value == 0)
    #expect(!deck.isPageMoving)
  }

  @Test func `space paging commits one space per gesture with a single detent`() {
    deck.beginSpacePaging()
    deck.updateSpacePaging(dx: -120, width: 402)
    deck.updateSpacePaging(dx: -260, width: 402)
    #expect(deck.aimedSpaceIndex == 1)
    deck.updateSpacePaging(dx: -300, width: 402)
    deck.endSpacePaging(dx: -300, velocity: 0, width: 402, reduceMotion: false)
    #expect(deck.snapshot.currentSpaceId == "work")
    #expect(app.haptics.played.filter { $0 == .selection }.count == 1)
    #expect(deck.spaceShift.value > 0 && deck.spaceShift.value < 402)
    #expect(deck.spaceShift.target == 0)
  }

  @Test func `a flick pages spaces with one detent even when the finger never crossed halfway`() {
    deck.beginSpacePaging()
    deck.updateSpacePaging(dx: -80, width: 402)
    deck.endSpacePaging(dx: -80, velocity: -900, width: 402, reduceMotion: true)
    #expect(deck.snapshot.currentSpaceId == "work")
    #expect(app.haptics.played.filter { $0 == .selection }.count == 1)
    #expect(!deck.isSpacePaging)
  }

  @Test func `opening a card selects it and shows the page`() throws {
    let tab = try #require(deck.tabs.first)
    #expect(deck.open(tab))
    #expect(app.selectedTab?.id == tab.id)
    #expect(app.shell.surface == .browsing)
  }

  @Test func `close all from an empty deck says there are no tabs`() {
    _ = source.perform(.closeAll)
    deck.refresh()
    deck.requestCloseAll()
    #expect(app.toasts.current?.title == "No Open Tabs")
  }

  @Test func `a tab with no Space is scoped to the default Space the source gave it, not the first one synced`() {
    let loose = CoreTab(id: "loose", url: "https://loose.example", title: "", isPrivate: false, lastActiveMs: 1)
    let snapshot = DeckSnapshot(
      tabs: [DeckTab(id: "loose", url: loose.url, title: "", host: "loose.example", isPrivate: false, spaceId: "home")],
      spaces: [Self.work, Self.home],
      currentSpaceId: "home"
    )
    let scope = snapshot.spaceScope(core: [loose])
    #expect(scope.contains(loose))
    #expect(!DeckSnapshot(tabs: snapshot.tabs, spaces: snapshot.spaces, currentSpaceId: "work").spaceScope(core: [loose]).contains(loose))
  }

  @Test func `the deck shares its current Space so bar swipes and the mini player stay in it`() {
    #expect(app.spaceScope.current == "home")
    #expect(app.spaceScope.known == ["home", "work"])
    let t2 = try! #require(app.tabs.tabs.first { $0.id == "t2" })
    #expect(app.spaceScope.contains(t2))
    source.assign("t2", to: "work")
    deck.refresh()
    #expect(app.spaceScope.assigned == ["t2": "work"])
    #expect(!app.spaceScope.contains(t2))
    deck.selectSpace(Self.work)
    #expect(app.spaceScope.current == "work")
    #expect(app.spaceScope.contains(t2))
    #expect(!app.spaceScope.contains(try! #require(app.tabs.tabs.first { $0.id == "t1" })))
  }

  @Test(arguments: [CoreEvent.spacesChanged, .resync])
  func `Spaces that load after the deck reach the tab count without opening the deck`(event: CoreEvent) throws {
    let t2 = try #require(app.tabs.tabs.first { $0.id == "t2" })
    let t4 = try #require(app.tabs.tabs.first { $0.id == "t4" })
    let source = ShellDeckSource(model: app)
    let deck = DeckModel(source: source, app: app)
    #expect(app.spaceScope == .unsplit)
    source.setSpaces([Self.home, Self.work])
    source.assign("t2", to: "work")
    app.handle(event)
    #expect(app.spaceScope.current == "home")
    #expect(!app.spaceScope.contains(t2))
    #expect(app.spaceScope.contains(t4))
    withExtendedLifetime(deck) {}
  }

  @Test func `a tab opened after the scope was shared counts in the default Space, even when another Space is listed first`() {
    let later = CoreTab(id: "later", url: "https://later.example", title: "", isPrivate: false, lastActiveMs: 1)
    let snapshot = DeckSnapshot(spaces: [Self.work, Self.home], currentSpaceId: "home", defaultSpaceId: "home")
    #expect(snapshot.spaceScope(core: []).contains(later))
  }

  @Test func `the background returns to the selected card, and cards, headers and searches do not`() throws {
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let current = try #require(deck.currentCard(geometry: geometry))
    #expect(current.tab.id == "t3")
    let scroll = CGFloat(deck.scroll.value)
    let count = deck.tabs.count
    #expect(geometry.isBackground(CGPoint(x: 201, y: 90), count: count, scroll: scroll))
    #expect(!geometry.isBackground(CGPoint(x: current.frame.midX, y: current.frame.midY), count: count, scroll: scroll))
    #expect(!geometry.isBackground(CGPoint(x: current.frame.midX, y: current.frame.minY - 14), count: count, scroll: scroll))
    #expect(!geometry.isBackground(CGPoint(x: 201, y: geometry.barCenterY), count: count, scroll: scroll))
    let grid = DeckGridLayout(geometry: geometry)
    let face = grid.faceFrame(at: 0, contentTop: 0, width: 402)
    #expect(!grid.isBackground(CGPoint(x: face.midX, y: face.midY), count: count, contentTop: grid.top, geometry: geometry))
    #expect(!grid.isBackground(CGPoint(x: face.midX, y: face.minY - 20), count: count, contentTop: grid.top, geometry: geometry))
    #expect(grid.isBackground(CGPoint(x: 201, y: face.midY), count: count, contentTop: grid.top, geometry: geometry))
    let gutter = CGPoint(x: 201, y: face.midY)
    #expect(!grid.isBackground(gutter, count: count, contentTop: geometry.barCenterY - gutter.y, geometry: geometry))
    let raised = CGPoint(x: current.frame.midX, y: current.frame.minY - 60)
    #expect(geometry.isBackground(raised, count: count, scroll: scroll))
    #expect(!geometry.isBackground(raised, count: count, scroll: scroll, lift: { _ in -50 }))
    let typing = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62, keyboardBottom: 336)
    #expect(deck.currentCard(geometry: typing) == nil)
    deck.setQuery("Tab")
    #expect(deck.currentCard(geometry: geometry) == nil)
  }

  @Test func `one Space or none leaves every tab in scope`() {
    let solo = AppModel(core: PreviewCoreServices(tabs: [], selectedId: nil), haptics: Haptics(recordsPlayed: true))
    _ = DeckModel(source: ShellDeckSource(model: solo, spaces: [Self.home]), app: solo)
    #expect(solo.spaceScope == .unsplit)
  }

  @Test func `swiping the deck while a menu closes shows the real card at once`() {
    deck.press("t3")
    deck.holdPress("t3")
    deck.showMenu(for: "t3")
    deck.coverMenu(for: "t3")
    let geometry = DeckGeometry(screen: CGSize(width: 402, height: 874), safeTop: 62)
    let start = CGPoint(x: geometry.cardFrame(0).midX, y: geometry.cardFrame(0).midY)
    DeckStackDriver().handle(DeckPanEvent(phase: .began, start: start, translation: CGSize(width: -12, height: 0), velocity: .zero), deck: deck, geometry: geometry, reduceMotion: false)
    #expect(deck.menuCoveredID == nil)
  }

  @Test func `a card stays pressed under its menu, hides once lifted, shows again once the menu has landed, then lets go`() {
    deck.press("t3")
    deck.holdPress("t3")
    deck.press(nil)
    deck.showMenu(for: "t3")
    #expect(deck.pressing["t3"]?.target == 1)
    #expect(deck.menuCoveredID == nil)
    deck.coverMenu(for: "t2")
    deck.coverMenu(for: "t3")
    #expect(deck.menuCoveredID == "t3")
    deck.press(nil)
    #expect(deck.menuCoveredID == "t3")
    deck.hideMenu(for: "t3")
    #expect(deck.menuCoveredID == nil)
    #expect(deck.pressing["t3"]?.isAnimating == true)
    #expect(deck.pressing["t3"]?.target == 0)
  }
}
