import Testing
@testable import ArdiaOnboarding

nonisolated struct OnboardingFlowTests {
  static let everything = OnboardingOffer(defaultBrowser: true, sync: true)
  static let nothing = OnboardingOffer(defaultBrowser: false, sync: false)
  static let syncOnly = OnboardingOffer(defaultBrowser: false, sync: true)
  static let browserOnly = OnboardingOffer(defaultBrowser: true, sync: false)

  @Test(arguments: [
    (everything, [OnboardingStep.welcome, .appearance, .searchEngine, .blocking, .defaultBrowser, .sync, .allSet]),
    (nothing, [.welcome, .appearance, .searchEngine, .blocking, .allSet]),
    (syncOnly, [.welcome, .appearance, .searchEngine, .blocking, .sync, .allSet]),
    (browserOnly, [.welcome, .appearance, .searchEngine, .blocking, .defaultBrowser, .allSet]),
  ])
  func `steps follow the fixed order and skip what is not offered`(offer: OnboardingOffer, expected: [OnboardingStep]) {
    #expect(OnboardingFlow.steps(for: offer) == expected)
  }

  @Test(arguments: [everything, nothing, syncOnly, browserOnly])
  func `next and previous walk the offered steps both ways`(offer: OnboardingOffer) {
    let steps = OnboardingFlow.steps(for: offer)
    for (current, following) in zip(steps, steps.dropFirst()) {
      #expect(OnboardingFlow.next(after: current, offer: offer) == following)
      #expect(OnboardingFlow.previous(before: following, offer: offer) == current)
    }
    #expect(OnboardingFlow.next(after: .allSet, offer: offer) == nil)
    #expect(OnboardingFlow.previous(before: .welcome, offer: offer) == nil)
  }

  @Test func `next from a step that is no longer offered goes to the following offered step`() {
    #expect(OnboardingFlow.next(after: .defaultBrowser, offer: Self.syncOnly) == .sync)
    #expect(OnboardingFlow.next(after: .sync, offer: Self.nothing) == .allSet)
  }

  @Test(arguments: [false, true])
  func `back from the first step finishes or returns to Settings`(fromSettings: Bool) {
    let back = OnboardingFlow.back(from: .welcome, offer: Self.everything, startedFromSettings: fromSettings)
    #expect(back == (fromSettings ? .returnToSettings : .finish))
  }

  @Test func `back from a later step goes to the previous offered step`() {
    #expect(OnboardingFlow.back(from: .allSet, offer: Self.nothing, startedFromSettings: true) == .step(.blocking))
    #expect(OnboardingFlow.back(from: .sync, offer: Self.everything, startedFromSettings: false) == .step(.defaultBrowser))
  }

  @Test(arguments: [
    (nil as Int?, everything, OnboardingStep.welcome),
    (99, everything, .welcome),
    (-1, everything, .welcome),
    (OnboardingStep.blocking.rawValue, nothing, .blocking),
    (OnboardingStep.sync.rawValue, everything, .sync),
    (OnboardingStep.sync.rawValue, browserOnly, .allSet),
    (OnboardingStep.defaultBrowser.rawValue, syncOnly, .sync),
    (OnboardingStep.defaultBrowser.rawValue, nothing, .allSet),
  ])
  func `restoration lands on an offered step`(stored: Int?, offer: OnboardingOffer, expected: OnboardingStep) {
    #expect(OnboardingFlow.restored(stored, offer: offer) == expected)
  }
}
