nonisolated public enum OnboardingFlow {
  public static func steps(for offer: OnboardingOffer) -> [OnboardingStep] {
    OnboardingStep.allCases.filter(offer.offers)
  }

  public static func next(after step: OnboardingStep, offer: OnboardingOffer) -> OnboardingStep? {
    OnboardingStep.allCases.first { $0.rawValue > step.rawValue && offer.offers($0) }
  }

  public static func previous(before step: OnboardingStep, offer: OnboardingOffer) -> OnboardingStep? {
    OnboardingStep.allCases.last { $0.rawValue < step.rawValue && offer.offers($0) }
  }

  public static func back(from step: OnboardingStep, offer: OnboardingOffer, startedFromSettings: Bool) -> OnboardingBack {
    if let previous = previous(before: step, offer: offer) { return .step(previous) }
    return startedFromSettings ? .returnToSettings : .finish
  }

  public static func restored(_ stored: Int?, offer: OnboardingOffer) -> OnboardingStep {
    guard let stored, let step = OnboardingStep(rawValue: stored) else { return .welcome }
    if offer.offers(step) { return step }
    return next(after: step, offer: offer) ?? .allSet
  }
}
