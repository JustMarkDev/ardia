nonisolated public struct OnboardingOffer: Hashable, Sendable {
  public var defaultBrowser: Bool
  public var sync: Bool

  public init(defaultBrowser: Bool, sync: Bool) {
    self.defaultBrowser = defaultBrowser
    self.sync = sync
  }

  public func offers(_ step: OnboardingStep) -> Bool {
    switch step {
    case .defaultBrowser: defaultBrowser
    case .sync: sync
    case .welcome, .appearance, .searchEngine, .blocking, .allSet: true
    }
  }
}
