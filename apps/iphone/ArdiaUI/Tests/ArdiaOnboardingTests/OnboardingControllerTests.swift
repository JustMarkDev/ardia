import ArdiaDesign
import ArdiaShell
import SwiftUI
import Testing
@testable import ArdiaOnboarding

@MainActor
struct OnboardingControllerTests {
  let model: AppModel
  let haptics: Haptics

  init() {
    let ticker = Ticker()
    haptics = Haptics(now: { ticker.tick() }, recordsPlayed: true)
    model = AppModel(core: PreviewCoreServices.demo())
    model.send(.beginOnboarding)
  }

  func controller(_ settings: InMemoryOnboardingSettings) -> OnboardingController {
    let controller = OnboardingController(model: model, settings: settings, haptics: haptics)
    controller.start()
    return controller
  }

  @Test func `advancing walks every offered step and keeps the model in sync`() {
    let controller = controller(InMemoryOnboardingSettings(offersDefaultBrowser: true, offersSync: true))
    #expect(model.onboardingStep == OnboardingStep.welcome.rawValue)
    var seen = [controller.step]
    while controller.step != .allSet {
      controller.advance()
      seen.append(controller.step)
      #expect(model.onboardingStep == controller.step.rawValue)
      #expect(controller.isForward)
    }
    #expect(seen == [.welcome, .appearance, .searchEngine, .blocking, .defaultBrowser, .sync, .allSet])
    #expect(haptics.played == Array(repeating: .selection, count: 6))
  }

  @Test func `back moves to the previous step`() {
    let controller = controller(InMemoryOnboardingSettings(offersDefaultBrowser: false))
    while controller.step != .allSet { controller.advance() }
    #expect(controller.step == .allSet)
    controller.back()
    #expect(controller.step == .blocking)
    #expect(!controller.isForward)
    #expect(model.onboardingStep == OnboardingStep.blocking.rawValue)
  }

  @Test func `back from the first step on launch finishes`() {
    let settings = InMemoryOnboardingSettings(offersDefaultBrowser: false)
    let controller = controller(settings)
    controller.back()
    #expect(!model.shell.isOnboarding)
    #expect(settings.value(for: .finishedOnboarding))
    #expect(model.onboardingStep == nil)
    #expect(model.shell.sheet == nil)
  }

  @Test func `back from the first step opened from Settings returns to Settings`() {
    let settings = InMemoryOnboardingSettings(offersDefaultBrowser: false, startedFromSettings: true)
    let controller = controller(settings)
    controller.back()
    #expect(!model.shell.isOnboarding)
    #expect(!settings.value(for: .finishedOnboarding))
    #expect(model.shell.sheet == .settings(page: nil))
    #expect(model.onboardingStep == nil)
  }

  @Test func `finishing writes finishedOnboarding and plays success`() {
    let settings = InMemoryOnboardingSettings(offersDefaultBrowser: false)
    let controller = controller(settings)
    while controller.step != .allSet { controller.advance() }
    controller.advance()
    #expect(settings.value(for: .finishedOnboarding))
    #expect(!model.shell.isOnboarding)
    #expect(model.onboardingStep == nil)
    #expect(haptics.played.last == .success)
  }

  @Test func `switches write at once`() {
    let settings = InMemoryOnboardingSettings(offersDefaultBrowser: false)
    let controller = controller(settings)
    controller.binding(for: .blockingTrackers).wrappedValue = false
    controller.binding(for: .telemetrySharing).wrappedValue = true
    #expect(!settings.value(for: .blockingTrackers))
    #expect(settings.value(for: .telemetrySharing))
    #expect(settings.value(for: .blockingAds))
  }

  @Test func `restoring a step that is no longer offered moves on`() {
    model.onboardingStep = OnboardingStep.sync.rawValue
    let controller = controller(InMemoryOnboardingSettings(offersDefaultBrowser: true, offersSync: false))
    #expect(controller.step == .allSet)
    #expect(model.onboardingStep == OnboardingStep.allSet.rawValue)
  }

  @Test func `a later scene restoration is picked up`() {
    let controller = controller(InMemoryOnboardingSettings(offersDefaultBrowser: true, offersSync: false))
    model.onboardingStep = OnboardingStep.defaultBrowser.rawValue
    controller.restoreFromModel()
    #expect(controller.step == .defaultBrowser)
  }

  @Test func `connect opens Settings at Connect and refocuses the heading on return`() {
    let controller = controller(InMemoryOnboardingSettings(offersDefaultBrowser: false, offersSync: true))
    controller.connectToMac()
    #expect(model.shell.sheet == .settings(page: "syncConnect"))
    #expect(model.shell.isOnboarding)
    controller.presentationChanged(isPresenting: true)
    #expect(controller.headingFocusRequest == 0)
    controller.presentationChanged(isPresenting: false)
    #expect(controller.headingFocusRequest == 1)
    controller.presentationChanged(isPresenting: false)
    #expect(controller.headingFocusRequest == 1)
  }

  @Test func `opening default browser settings records it and advances`() {
    let settings = InMemoryOnboardingSettings(offersDefaultBrowser: true)
    model.onboardingStep = OnboardingStep.defaultBrowser.rawValue
    let controller = controller(settings)
    controller.openDefaultBrowserSettings()
    #expect(settings.openedDefaultBrowserSettings == 1)
    #expect(controller.step == .allSet)
  }
}
