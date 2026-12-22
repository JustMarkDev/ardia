import Foundation
import Observation
import Synchronization
import SwiftUI
import Testing
@testable import ArdiaShell

struct AppModelTests {
  let core = PreviewCoreServices.demo()

  func model() -> AppModel {
    AppModel(core: core, signer: SignedWith(key: "secret"), toastClock: ManualClock())
  }

  @Test func `starts on the start page when nothing is selected`() {
    #expect(model().shell.surface == .start)
  }

  @Test func `a default browser link opens a page and marks the app`() throws {
    let model = model()
    model.receive(url: try #require(URL(string: "https://example.com")))
    #expect(model.shell.surface == .browsing)
    #expect(model.selectedTab?.url == "https://example.com")
    #expect(model.openedAsDefaultBrowser)
    #expect(model.tabs.tabs.count == 3)
  }

  @Test func `forgetting the session shows the start page with nothing over it`() throws {
    let model = model()
    model.receive(url: try #require(URL(string: "https://example.com")))
    model.isIncognito = true
    model.send(.present(.settings(page: "privacy")))
    _ = try core.apply(.closeAll, nowMs: 5)
    model.forgetSession()
    #expect(model.tabs.tabs.isEmpty)
    #expect(model.shell.surface == .start)
    #expect(!model.shell.isPresenting)
    #expect(!model.isIncognito)
  }

  @Test func `a repeated open within ten seconds is dropped`() throws {
    let model = model()
    let url = try #require(URL(string: "https://example.com"))
    model.receive(url: url)
    #expect(model.receive(url: url) == .failure(.duplicate))
    #expect(model.tabs.tabs.count == 3)
  }

  @Test func `refused links change nothing`() throws {
    let model = model()
    model.receive(url: try #require(URL(string: "ardiarust://open?url=javascript%3Aalert(1)")))
    #expect(model.shell.surface == .start)
    #expect(model.tabs.tabs.count == 2)
    #expect(model.lastRefusal != nil)
  }

  @Test func `links wait through onboarding and replay after`() throws {
    let model = model()
    model.send(.beginOnboarding)
    model.receive(url: try #require(URL(string: "https://example.com")))
    #expect(model.heldLink != nil)
    #expect(model.shell.surface == .start)
    model.send(.finishOnboarding)
    #expect(model.heldLink == nil)
    #expect(model.shell.surface == .browsing)
  }

  @Test func `signed voice opens the voice cover`() throws {
    let model = model()
    model.receive(url: try #require(URL(string: "ardiarust://voice?sig=secret")))
    #expect(model.shell.cover == .voiceSearch)
  }

  @Test func `handoff opens web pages only`() {
    let model = model()
    let activity = NSUserActivity(activityType: NSUserActivityTypeBrowsingWeb)
    activity.webpageURL = URL(string: "https://apple.com")
    model.receive(userActivity: activity)
    #expect(model.selectedTab?.url == "https://apple.com")
    let other = NSUserActivity(activityType: "com.example.other")
    #expect(model.receive(userActivity: other) == .failure(.unknownRoute))
  }

  @Test func `a tabs event the model already has publishes nothing`() throws {
    let model = model()
    model.handle(.resync)
    model.selectTab(id: "demo-1")
    let published = Mutex(0)
    withObservationTracking {
      _ = model.tabs
      _ = model.shell
    } onChange: {
      published.withLock { $0 += 1 }
    }
    model.handle(.tabsChanged(revision: model.tabs.revision))
    model.refreshTabs()
    #expect(published.withLock { $0 } == 0)
    try core.apply(.close(id: "demo-2"), nowMs: 5)
    model.handle(.tabsChanged(revision: core.tabsRevision))
    #expect(published.withLock { $0 } == 1)
    #expect(model.tabs.tabs.map(\.id) == ["demo-1"])
  }

  @Test func `memory warnings trim the core`() {
    let model = model()
    model.didReceiveMemoryWarning()
    model.didReceiveMemoryWarning()
    #expect(model.memoryWarnings == 2)
    #expect(core.trimCount == 2)
  }

  @Test func `going to the background checkpoints the core`() async {
    let model = model()
    model.scenePhaseChanged(.active)
    model.scenePhaseChanged(.background)
    for _ in 0..<1000 where core.checkpointCount == 0 { await Task.yield() }
    #expect(core.checkpointCount == 1)
  }

  @Test func `a closed core shows the unsaved toast`() async {
    let model = model()
    await core.close()
    model.selectTab(id: "demo-1")
    #expect(model.toasts.current?.key == "unsaved")
  }

  @Test func `closing the selected tab returns to start`() {
    let model = model()
    model.selectTab(id: "demo-1")
    #expect(model.shell.surface == .browsing)
    model.closeTab(id: "demo-1")
    #expect(model.shell.surface == .start)
  }

  @Test func `restoration brings back the deck and a restorable sheet`() {
    let model = model()
    model.restore(ShellRestoration(surface: .deck, sheet: .archive, onboardingStep: 2))
    #expect(model.shell.surface == .deck)
    #expect(model.shell.sheet == .archive)
    #expect(model.onboardingStep == 2)
    #expect(model.restoration.surface == .deck)
  }

  @Test func `restoring browsing without a page lands on start`() {
    let model = model()
    model.restore(ShellRestoration(surface: .browsing, sheet: nil, onboardingStep: nil))
    #expect(model.shell.surface == .start)
  }

  @Test func `core events refresh tabs and storage problems warn`() throws {
    let model = model()
    _ = try core.apply(.select(id: "demo-2"), nowMs: 1)
    model.handle(.tabsChanged(revision: 1))
    #expect(model.selectedTab?.id == "demo-2")
    model.handle(.storageProblem(code: .full))
    #expect(model.toasts.current?.key == "unsaved")
    model.handle(.storageProblem(code: .changeDropped))
    #expect(model.toasts.current?.key == "storage-dropped")
  }

  @Test func `launch options drive the demo states`() {
    let model = model()
    model.apply(LaunchOptions(arguments: ["-ArdiaToast", "copied", "-ArdiaSurface", "deck"]))
    #expect(model.shell.surface == .deck)
    #expect(model.toasts.current?.title == "Copied Link")
  }
}
