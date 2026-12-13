import ArdiaSystem
import Foundation
import Testing

struct ShareOutboxTests {
  @Test func sendingToASpaceQueuesOneSendToMacItem() {
    let outbox = RecordingOutbox()
    var signals = 0
    let model = Fixtures.model(outbox: outbox, signals: { signals += 1 })
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    model.send(to: Fixtures.work)
    #expect(outbox.requests == [.sendToMac(url: "https://example.com/a", title: "Example", deviceId: "mac-1", spaceId: "work")])
    #expect(signals == 1)
    #expect(model.done == .space("work"))
    #expect(model.completions == 1)
  }

  @Test func sendingToASpacelessMacLeavesTheSpaceEmpty() {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox)
    model.show(Fixtures.page, snapshot: SystemSnapshot(isSyncEnabled: true, macs: [Fixtures.mac]))
    #expect(model.spaces.isEmpty)
    model.send(to: nil)
    #expect(outbox.requests == [.sendToMac(url: "https://example.com/a", title: "Example", deviceId: "mac-1", spaceId: nil)])
    #expect(model.done == .mac("mac-1"))
  }

  @Test func aRepeatWithinTenSecondsIsNotQueuedAgain() {
    let outbox = RecordingOutbox()
    let recents = MemoryRecents()
    let first = Fixtures.model(outbox: outbox, recents: recents, nowMs: 1_000_000)
    first.show(Fixtures.page, snapshot: Fixtures.snapshot)
    first.send(to: Fixtures.work)
    let second = Fixtures.model(outbox: outbox, recents: recents, nowMs: 1_005_000)
    second.show(Fixtures.page, snapshot: Fixtures.snapshot)
    second.send(to: Fixtures.work)
    let third = Fixtures.model(outbox: outbox, recents: recents, nowMs: 1_011_000)
    third.show(Fixtures.page, snapshot: Fixtures.snapshot)
    third.send(to: Fixtures.work)
    #expect(outbox.requests.count == 2)
    #expect(second.done == .space("work"))
  }

  @Test func addToPhoneCarriesTheChosenSpace() {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox)
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    model.addToPhone(Fixtures.home)
    #expect(outbox.requests == [.addTab(url: "https://example.com/a", title: "Example", spaceId: "home")])
    #expect(model.done == .phone)
  }

  @Test func addToPhoneWithoutSyncHasNoSpace() {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox)
    model.show(Fixtures.page, snapshot: .empty)
    #expect(model.phoneSpaces.isEmpty)
    model.addToPhone(model.phoneSpaces.first)
    #expect(outbox.requests == [.addTab(url: "https://example.com/a", title: "Example", spaceId: nil)])
  }

  @Test func openInArdiaQueuesNothingWhenTheAppOpens() async {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox, opens: true)
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    await model.openInArdia()
    #expect(outbox.requests.isEmpty)
    #expect(model.opensLater == false)
  }

  @Test func openInArdiaQueuesTheLinkWhenTheAppCannotOpen() async {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox, opens: false)
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    await model.openInArdia()
    #expect(outbox.requests == [.open(url: "https://example.com/a")])
    #expect(model.opensLater)
    #expect(model.done == .open)
  }

  @Test func aFailedWriteShowsCouldNotSaveAndAllowsAnotherTry() {
    let model = Fixtures.model(outbox: RecordingOutbox(fails: true))
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    model.addToPhone(nil)
    #expect(model.saveNote == .couldNotSave)
    #expect(model.failures == 1)
    #expect(model.isFinished == false)
  }

  @Test func aFullOutboxAsksThePersonToOpenArdia() {
    let model = Fixtures.model(outbox: RecordingOutbox(fails: true, failure: .full))
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    model.send(to: Fixtures.work)
    #expect(model.saveNote == .tooManyWaiting)
    #expect(String(localized: ShareNote.tooManyWaiting.title) == "Too Many Waiting")
    #expect(String(localized: ShareNote.tooManyWaiting.detail) == "Open Ardia to send them, then try again.")
  }

  @Test func otherFailuresKeepTheGenericNote() {
    #expect(ShareNote(failure: .full) == .tooManyWaiting)
    #expect(ShareNote(failure: .refused) == .couldNotSave)
    #expect(ShareNote(failure: .unavailable) == .couldNotSave)
    #expect(ShareNote(failure: nil) == .couldNotSave)
  }

  @Test func nothingIsQueuedOnceFinished() {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox)
    model.show(Fixtures.page, snapshot: Fixtures.snapshot)
    model.addToPhone(nil)
    model.send(to: Fixtures.work)
    #expect(outbox.requests.count == 1)
  }

  @Test func refusedAndEmptySharesQueueNothing() {
    let outbox = RecordingOutbox()
    for item in [SharedItem(content: .refused(scheme: "javascript")), SharedItem(content: .nothing)] {
      let model = Fixtures.model(outbox: outbox)
      model.show(item, snapshot: Fixtures.snapshot)
      model.send(to: Fixtures.work)
      model.addToPhone(nil)
      #expect(model.status == nil)
    }
    #expect(outbox.requests.isEmpty)
  }

  @Test func choosingOneOfSeveralLinksMakesItThePage() {
    let outbox = RecordingOutbox()
    let model = Fixtures.model(outbox: outbox)
    let second = CheckedLink(url: "https://b.example/", host: "b.example")
    model.show(SharedItem(content: .links([CheckedLink(url: "https://a.example/", host: "a.example"), second])), snapshot: Fixtures.snapshot)
    model.choose(second)
    model.addToPhone(nil)
    #expect(outbox.requests == [.addTab(url: "https://b.example/", title: "", spaceId: nil)])
  }

  @Test func aSpaceTheMacDoesNotReceiveIsRefused() {
    let other = SystemSpace(id: "other", name: "Other", receivers: [])
    #expect(ShareOutboxPlan.send(Fixtures.page, to: Fixtures.mac, space: other) == nil)
  }

  @Test func plannedTitlesAreFlattenedAndCapped() throws {
    let item = SharedItem(content: Fixtures.page.content, title: "Line\none\u{202E}" + String(repeating: "x", count: 900))
    let request = try #require(ShareOutboxPlan.add(item, space: nil))
    guard case .addTab(_, let title, _) = request else {
      Issue.record("expected addTab")
      return
    }
    #expect(title.count == LinkRules.longestTitle)
    #expect(!title.contains("\n"))
    #expect(!title.unicodeScalars.contains("\u{202E}"))
  }

  @Test func statusNotesFollowPairingNetworkAndLastSeen() {
    let paired = Fixtures.model(nowMs: 1_000_000)
    paired.show(Fixtures.page, snapshot: .empty)
    #expect(paired.status == .notPaired)
    let offline = Fixtures.model(nowMs: 1_000_000)
    offline.show(Fixtures.page, snapshot: Fixtures.snapshot)
    offline.setOffline(true)
    #expect(offline.status == .noNetwork)
    let stale = Fixtures.model(nowMs: 1_000_000 + ShareTargets.offlineAfterMs + 1)
    stale.show(Fixtures.page, snapshot: Fixtures.snapshot)
    #expect(stale.status == .macOffline)
  }

  @Test func actionOpensWithoutQueueingWhenTheAppOpens() async throws {
    let outbox = RecordingOutbox()
    let opened = OpenedLinks()
    let result = await ActionOpenFlow.run(Fixtures.page, open: { opened.add($0) }, outbox: outbox, signal: {})
    #expect(result == nil)
    #expect(outbox.requests.isEmpty)
    let url = try #require(opened.links.first)
    #expect(url.absoluteString == "ardiarust://open?url=https%3A%2F%2Fexample.com%2Fa")
    let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
    #expect(!items.contains { $0.name == "key" })
  }

  @Test(arguments: [(true, false, OpenFallback?.some(.opensLater)), (false, true, .couldNotOpen)])
  func actionFallsBackWhenTheAppDoesNotOpen(writes: Bool, fails: Bool, expected: OpenFallback?) async {
    let outbox = RecordingOutbox(fails: fails)
    let result = await ActionOpenFlow.run(Fixtures.page, open: { _ in false }, outbox: outbox, signal: {})
    #expect(result == expected)
    #expect(outbox.requests.count == (writes ? 1 : 0))
  }

  @Test func actionWithAFullOutboxSaysTooManyWaiting() async {
    let result = await ActionOpenFlow.run(Fixtures.page, open: { _ in false }, outbox: RecordingOutbox(fails: true, failure: .full), signal: {})
    #expect(result == .tooManyWaiting)
  }

  @Test func actionWithoutAPageSaysSo() async {
    let result = await ActionOpenFlow.run(SharedItem(content: .nothing), open: { _ in true }, outbox: RecordingOutbox(), signal: {})
    #expect(result == .noWebPage)
  }
}
