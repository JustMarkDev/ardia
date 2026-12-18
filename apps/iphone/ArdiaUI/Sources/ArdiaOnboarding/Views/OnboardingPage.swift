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
      VStack(spacing: OnboardingLayout.wordsGap) {
        if let hero {
          HeroTile(systemImage: hero)
            .padding(.bottom, Spacing.tight)
        }
        title
          .textRole(.display).bold()
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
          .onboardingHeading(isLive: isLive)
        if let subtitle {
          Text(subtitle)
            .textRole(.body)
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            .foregroundStyle(OnboardingInk.subtitle.style)
            .contentTransition(.opacity)
            .animation(OnboardingMotion.stepReduced.animation, value: subtitle)
        }
      }
      .frame(maxWidth: .infinity)
      .padding(.top, Spacing.section)
      .padding(.horizontal, OnboardingLayout.wordsInset)
      .padding(.bottom, Spacing.medium)
      illustration
        .padding(.horizontal, OnboardingLayout.illustrationInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
      VStack(spacing: OnboardingLayout.actionsGap) {
        actions
      }
      .padding(.top, Spacing.medium)
      .padding(.horizontal, OnboardingLayout.actionsInset)
      .padding(.bottom, OnboardingLayout.actionsBottom)
    }
  }
}
