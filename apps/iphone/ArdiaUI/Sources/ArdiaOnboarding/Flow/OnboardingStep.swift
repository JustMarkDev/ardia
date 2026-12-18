nonisolated public enum OnboardingStep: Int, CaseIterable, Hashable, Sendable {
  case welcome
  case appearance
  case searchEngine
  case blocking
  case defaultBrowser
  case sync
  case allSet
}
