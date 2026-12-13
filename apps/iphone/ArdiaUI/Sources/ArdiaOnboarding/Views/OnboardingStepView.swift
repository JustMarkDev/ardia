import ArdiaDesign
import SwiftUI

struct OnboardingStepView: View {
  let step: OnboardingStep
  let isLive: Bool

  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  var body: some View {
    if OnboardingLayout.scrolls(fontScale: Typography.fontScale(for: dynamicTypeSize)) {
      GeometryReader { proxy in
        ScrollView {
          OnboardingStepContent(step: step, isLive: isLive)
            .frame(minHeight: max(OnboardingLayout.minPage, proxy.size.height))
        }
        .scrollBounceBehavior(.basedOnSize)
      }
    } else {
      OnboardingStepContent(step: step, isLive: isLive)
    }
  }
}
