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
    #expect(abs(deck.scroll.value - -1) < 0.001)

    for step in 1...120 {
      clock.withLock { $0 = Double(step) / 60 }
      flight.offset.tick()
      deck.scroll.tick()
    }
    #expect(deck.flights.isEmpty)
    #expect(abs(deck.scroll.value) < 0.001)
    #expect(abs(geometry.cardFrame(0 - CGFloat(deck.scroll.value)).midX - geometry.cardFrame(0).midX) < 0.5)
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

  @Test func `a slow lift arms at a third of the card, disarms when lowered and springs back with the release velocity`() {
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
    deck.updateLift(-150, velocity: 0, cardHeight: geometry.cardHeight)
    deck.endLift(dy: -150, velocity: 0, geometry: geometry, reduceMotion: false)
    clock.withLock { $0 = 0.05 }
    deck.liftOffset.tick()
    let midFlight = deck.liftOffset.value
    #expect(midFlight < -20 && midFlight > -150)
    deck.beginLift("t3")
    #expect(deck.lifted?.id == "t3")
    deck.updateLift(0, velocity: 0, cardHeight: geometry.cardHeight)
    #expect(abs(deck.liftOffset.value - midFlight) < 0.001)
    deck.updateLift(-10, velocity: 0, cardHeight: geometry.cardHeight)
    #expect(abs(deck.liftOffset.value - (midFlight - 10)) < 0.001)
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

  @Test func `one Space or none leaves every tab in scope`() {
    let solo = AppModel(core: PreviewCoreServices(tabs: [], selectedId: nil), haptics: Haptics(recordsPlayed: true))
    _ = DeckModel(source: ShellDeckSource(model: solo, spaces: [Self.home]), app: solo)
    #expect(solo.spaceScope == .unsplit)
  }
}
