import ArdiaDesign
import SwiftUI

struct OnboardingPage<Illustration: View, Actions: View>: View {
  let title: Text
  let subtitle: String?
  var hero: String?
  let isLive: Bool
  @ViewBuilder let illustration: Illustration
  @ViewBuilder let actions: Actions

  var body: some View {
    VStack(spacing: 0) {
      VStack(spacing: 0) {
        if let hero {
          HeroTile(systemImage: hero)
            .padding(.bottom, OnboardingLayout.heroGap)
        }
        illustration
      }
      .padding(.horizontal, OnboardingLayout.illustrationInset)
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      VStack(spacing: OnboardingLayout.wordsGap) {
        title
          .font(.title.bold())
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
          .onboardingHeading(isLive: isLive)
        if let subtitle {
          Text(subtitle)
            .font(.body)
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            .foregroundStyle(OnboardingInk.subtitle.style)
            .contentTransition(.opacity)
            .animation(OnboardingMotion.stepReduced.animation, value: subtitle)
        }
      }
      .frame(maxWidth: .infinity)
      .padding(.top, OnboardingLayout.wordsTop)
      .padding(.horizontal, OnboardingLayout.wordsInset)
      VStack(spacing: OnboardingLayout.actionsGap) {
        actions
      }
      .padding(.top, OnboardingLayout.actionsTop)
      .padding(.horizontal, OnboardingLayout.actionsInset)
      .padding(.bottom, OnboardingLayout.actionsBottom)
    }
  }
}
