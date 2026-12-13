nonisolated public enum OnboardingSettingKey: String, CaseIterable, Hashable, Sendable {
  case blockingAds
  case blockingTrackers
  case blockingCookieBanners
  case telemetrySharing
  case finishedOnboarding

  public var defaultValue: Bool {
    switch self {
    case .blockingAds, .blockingTrackers, .blockingCookieBanners: true
    case .telemetrySharing, .finishedOnboarding: false
    }
  }
}
