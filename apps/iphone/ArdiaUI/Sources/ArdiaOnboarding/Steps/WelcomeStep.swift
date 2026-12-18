import ArdiaDesign
import SwiftUI

struct WelcomeStep: View {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var hasAppeared = false

  var body: some View {
    let progress: CGFloat = hasAppeared ? 1 : 0
    VStack(spacing: 0) {
      Spacer(minLength: 0)
      WelcomeIcon()
        .rotationEffect(.degrees(reduceMotion ? OnboardingMotion.tiltTo : OnboardingMotion.tiltFrom + (OnboardingMotion.tiltTo - OnboardingMotion.tiltFrom) * progress))
        .scaleEffect(reduceMotion ? 1 : OnboardingMotion.iconScaleFrom + (1 - OnboardingMotion.iconScaleFrom) * progress)
        .opacity(progress)
        .padding(.bottom, OnboardingLayout.welcomeIconBottom)
      VStack(spacing: OnboardingLayout.wordsGap) {
        ViewThatFits(in: .horizontal) {
          Text("Meet your new favorite browser").fixedSize()
          Text("Meet your new favorite\nbrowser").fixedSize()
          Text("Meet your new favorite browser").fixedSize(horizontal: false, vertical: true)
        }
        .textRole(.display).bold()
        .multilineTextAlignment(.center)
        .accessibilityLabel("Meet your new favorite browser")
        .onboardingHeading(isLive: isLive)
        Text("Get what you want twice as fast.")
          .textRole(.body)
          .foregroundStyle(OnboardingInk.subtitle.style)
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
      }
      .frame(maxWidth: .infinity)
      .padding(.horizontal, OnboardingLayout.wordsInset)
      .offset(y: reduceMotion ? 0 : (1 - progress) * OnboardingMotion.wordsRise)
      .opacity(progress)
      Spacer(minLength: 0)
      OnboardingPrimaryButton(title: "Get Started", action: controller.advance)
        .padding(.top, OnboardingLayout.welcomeActionsTop)
        .padding(.horizontal, OnboardingLayout.actionsInset)
        .padding(.bottom, OnboardingLayout.actionsBottom)
        .opacity(progress)
    }
    .onAppear(perform: appear)
  }

  private func appear() {
    guard !hasAppeared else { return }
    withAnimation(OnboardingMotion.rise(reduceMotion: reduceMotion)) {
      hasAppeared = true
    }
  }
}
