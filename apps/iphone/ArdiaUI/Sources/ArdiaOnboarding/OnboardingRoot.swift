import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct OnboardingRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.onboardingSettings) private var injected
  @Environment(\.haptics) private var haptics
  @State private var fallback = InMemoryOnboardingSettings.demo()

  public init() {}

  public var body: some View {
    let settings = injected ?? fallback
    OnboardingStage(model: model, settings: settings, haptics: haptics)
      .id(ObjectIdentifier(settings))
  }
}

#Preview("Launch") {
  let model = AppModel.preview()
  OnboardingRoot()
    .environment(model)
    .environment(\.onboardingSettings, InMemoryOnboardingSettings(offersDefaultBrowser: true, offersSync: true))
}

#Preview("No Default Browser, No Sync") {
  OnboardingRoot()
    .environment(AppModel.preview())
    .environment(\.onboardingSettings, InMemoryOnboardingSettings(offersDefaultBrowser: false, offersSync: false))
}
