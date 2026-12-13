import Foundation
import Synchronization
import Testing
@testable import ArdiaShell

final class DeliveringCore: CoreServices {
  let base = PreviewCoreServices.demo()
  let report: OutboxReport
  let cycles = Mutex(0)

  init(report: OutboxReport) {
    self.report = report
  }

  func validateExternalUrl(_ text: String, source: UrlSource) throws(CoreError) -> ValidatedUrl {
    try base.validateExternalUrl(text, source: source)
  }

  func displayUrl(_ url: String) -> DisplayUrl { base.displayUrl(url) }
  var tabsRevision: UInt64 { base.tabsRevision }
  func tabsSnapshot() -> CoreTabsSnapshot { base.tabsSnapshot() }
  func apply(_ action: CoreTabAction, nowMs: Int64) throws(CoreError) -> CoreTabsSnapshot { try base.apply(action, nowMs: nowMs) }
  func ingestOutbox() async throws(CoreError) -> UInt32 { report.applied }
  func ingestOutboxReport() async throws(CoreError) -> OutboxReport { report }
  func runSyncCycle() async { cycles.withLock { $0 += 1 } }
  func checkpoint() async throws(CoreError) {}
  func trimMemory() {}
  func close() async {}
  func events() -> AsyncStream<CoreEvent> { base.events() }
  var omnibox: (any OmniboxServices)? { nil }
}

struct AwaitedBackgroundWork: BackgroundWork {
  let finished: AsyncStream<Void>.Continuation

  func run(named name: String, _ work: @escaping () async -> Void) {
    let finished = finished
    Task {
      await work()
      finished.yield()
    }
  }
}

struct OutboxSyncTests {
  func ingest(_ report: OutboxReport, syncEnabled: Bool = false) async -> (DeliveringCore, AppModel) {
    let core = DeliveringCore(report: report)
    let (stream, continuation) = AsyncStream.makeStream(of: Void.self)
    let model = AppModel(core: core, background: AwaitedBackgroundWork(finished: continuation), toastClock: ManualClock())
    model.isSyncEnabled = { syncEnabled }
    model.ingestOutbox()
    for await _ in stream { break }
    return (core, model)
  }

  @Test func `delivered sends start a sync cycle`() async {
    let (core, model) = await ingest(OutboxReport(applied: 1, delivered: 2, waiting: 3))
    #expect(core.cycles.withLock { $0 } == 1)
    #expect(model.outboxWaiting == 3)
  }

  @Test(arguments: [true, false]) func `waiting sends run a cycle only while paired`(paired: Bool) async {
    let (core, _) = await ingest(OutboxReport(applied: 2, waiting: 1), syncEnabled: paired)
    #expect(core.cycles.withLock { $0 } == (paired ? 1 : 0))
  }

  @Test func `the waiting event updates the badge count`() {
    let model = AppModel(core: PreviewCoreServices.demo(), toastClock: ManualClock())
    model.handle(.outboxWaiting(count: 4))
    #expect(model.outboxWaiting == 4)
  }
}
