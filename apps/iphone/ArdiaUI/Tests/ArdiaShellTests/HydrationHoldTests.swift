import ArdiaDesign
import Synchronization
import Testing
@testable import ArdiaShell

final class OpeningCore: CoreServices {
  let base: PreviewCoreServices
  let opening = Mutex(true)

  init(tabs: [CoreTab] = [], selectedId: String? = nil) {
    base = PreviewCoreServices(tabs: tabs, selectedId: selectedId)
  }

  func finishOpening() { opening.withLock { $0 = false } }

  var isOpening: Bool { opening.withLock { $0 } }

  func validateExternalUrl(_ text: String, source: UrlSource) throws(CoreError) -> ValidatedUrl {
    try base.validateExternalUrl(text, source: source)
  }

  func displayUrl(_ url: String) -> DisplayUrl { base.displayUrl(url) }
  var tabsRevision: UInt64 { isOpening ? 0 : base.tabsRevision }
  func tabsSnapshot() -> CoreTabsSnapshot { isOpening ? .empty : base.tabsSnapshot() }
  func apply(_ action: CoreTabAction, nowMs: Int64) throws(CoreError) -> CoreTabsSnapshot { try base.apply(action, nowMs: nowMs) }
  func ingestOutbox() async throws(CoreError) -> UInt32 { 0 }
  func checkpoint() async throws(CoreError) { try await base.checkpoint() }
  func trimMemory() { base.trimMemory() }
  func close() async { await base.close() }
  func events() -> AsyncStream<CoreEvent> { base.events() }
  var omnibox: (any OmniboxServices)? { nil }
}

struct HydrationHoldTests {
  let restoredTab = CoreTab(id: "restored", url: "https://ardia.dev/", title: "Ardia", isPrivate: false, lastActiveMs: 1)

  func model(_ core: any CoreServices) -> AppModel {
    AppModel(core: core, toastClock: ManualClock())
  }

  @Test func `a core that is still opening holds the start page until its resync restores the tab`() {
    let core = OpeningCore(tabs: [restoredTab], selectedId: "restored")
    let model = model(core)
    #expect(model.shell.surface == .start)
    #expect(model.awaitingHydration)
    #expect(model.holdsStartForHydration)
    model.handle(.resync)
    #expect(model.awaitingHydration)
    core.finishOpening()
    model.handle(.resync)
    #expect(!model.awaitingHydration)
    #expect(!model.holdsStartForHydration)
    #expect(model.shell.surface == .browsing)
    #expect(model.selectedTab?.id == "restored")
  }

  @Test func `an empty core releases the hold on resync and shows the start page`() {
    let core = OpeningCore()
    let model = model(core)
    #expect(model.awaitingHydration)
    core.finishOpening()
    model.handle(.resync)
    #expect(!model.awaitingHydration)
    #expect(model.shell.surface == .start)
  }

  @Test func `the hydration wait running out shows the start page`() {
    let model = model(OpeningCore(tabs: [restoredTab], selectedId: "restored"))
    #expect(model.holdsStartForHydration)
    model.stopAwaitingHydration()
    #expect(!model.awaitingHydration)
    #expect(!model.holdsStartForHydration)
    #expect(model.shell.surface == .start)
    #expect(AppModel.hydrationWait == .milliseconds(250))
  }

  @Test func `cores that open synchronously never hold the start page`() {
    let model = model(PreviewCoreServices.demo())
    #expect(!model.awaitingHydration)
    #expect(!model.holdsStartForHydration)
  }

  @Test func `onboarding and search show through the hold`() {
    let model = model(OpeningCore())
    model.send(.beginOnboarding)
    #expect(model.awaitingHydration)
    #expect(!model.holdsStartForHydration)
    model.send(.finishOnboarding)
    model.send(.openSearch(SearchSession(anchor: .address, query: "", incognito: false)))
    #expect(!model.holdsStartForHydration)
  }
}
