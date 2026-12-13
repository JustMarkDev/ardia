import ArdiaDesign
import ArdiaShell
import Observation
import SwiftUI

@Observable
public final class OnboardingController {
  public private(set) var step: OnboardingStep
  public private(set) var isForward = true
  public private(set) var headingFocusRequest = 0

  @ObservationIgnored public let settings: any OnboardingSettings
  @ObservationIgnored private let model: AppModel
  @ObservationIgnored private let haptics: Haptics?
  @ObservationIgnored private var handedToSettings = false

  public init(model: AppModel, settings: any OnboardingSettings, haptics: Haptics?) {
    self.model = model
    self.settings = settings
    self.haptics = haptics
    step = OnboardingFlow.restored(model.onboardingStep, offer: settings.offer)
  }

  public func start() {
    model.onboardingStep = step.rawValue
    haptics?.prepare(.selection)
  }

  public func restoreFromModel() {
    guard let stored = model.onboardingStep, stored != step.rawValue else { return }
    move(to: OnboardingFlow.restored(stored, offer: settings.offer), forward: true)
  }

  public func advance() {
    guard let next = OnboardingFlow.next(after: step, offer: settings.offer) else {
      finish()
      return
    }
    move(to: next, forward: true)
    _ = haptics?.play(.selection)
  }

  public func back() {
    switch OnboardingFlow.back(from: step, offer: settings.offer, startedFromSettings: settings.startedFromSettings) {
    case .step(let previous):
      move(to: previous, forward: false)
      _ = haptics?.play(.selection)
    case .returnToSettings:
      close()
      model.send(.present(.settings(page: nil)))
    case .finish:
      finish()
    }
  }

  public var canSwipeBack: Bool {
    if case .step = OnboardingFlow.back(from: step, offer: settings.offer, startedFromSettings: settings.startedFromSettings) { return true }
    return false
  }

  public var canSwipeForward: Bool {
    OnboardingFlow.next(after: step, offer: settings.offer) != nil
  }

  public func finish() {
    settings.set(.finishedOnboarding, to: true)
    _ = haptics?.play(.success)
    close()
  }

  public func setSetting(_ key: OnboardingSettingKey, to value: Bool) {
    settings.set(key, to: value)
  }

  public func openDefaultBrowserSettings() {
    settings.willOpenDefaultBrowserSettings()
    advance()
  }

  public func connectToMac() {
    handedToSettings = true
    model.send(.present(.settings(page: "syncConnect")))
  }

  public func presentationChanged(isPresenting: Bool) {
    guard handedToSettings, !isPresenting else { return }
    handedToSettings = false
    headingFocusRequest += 1
  }

  private func move(to next: OnboardingStep, forward: Bool) {
    isForward = forward
    step = next
    model.onboardingStep = next.rawValue
  }

  private func close() {
    model.onboardingStep = nil
    withAnimation(Motion.fade) {
      model.send(.finishOnboarding)
    }
  }
}
