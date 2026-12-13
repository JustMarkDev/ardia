nonisolated public enum OnboardingBack: Hashable, Sendable {
  case step(OnboardingStep)
  case returnToSettings
  case finish
}
