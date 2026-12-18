import SwiftUI

struct OnboardingStepContent: View {
  let step: OnboardingStep
  let isLive: Bool

  var body: some View {
    switch step {
    case .welcome: WelcomeStep(isLive: isLive)
    case .appearance: AppearanceStep(isLive: isLive)
    case .searchEngine: SearchEngineStep(isLive: isLive)
    case .blocking: BlockingStep(isLive: isLive)
    case .defaultBrowser: DefaultBrowserStep(isLive: isLive)
    case .sync: SyncStep(isLive: isLive)
    case .allSet: AllSetStep(isLive: isLive)
    }
  }
}
