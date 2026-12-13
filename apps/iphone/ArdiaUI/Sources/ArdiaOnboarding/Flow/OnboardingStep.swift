nonisolated public enum OnboardingStep: Int, CaseIterable, Hashable, Sendable {
  case welcome
  case blocking
  case defaultBrowser
  case sync
  case allSet
}
