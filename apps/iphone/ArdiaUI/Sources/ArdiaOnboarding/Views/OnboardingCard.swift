import ArdiaDesign
import SwiftUI

struct OnboardingCard<Content: View>: View {
  @ViewBuilder let content: Content

  var body: some View {
    VStack(spacing: 0) {
      content
    }
    .padding(.vertical, OnboardingLayout.cardInset)
    .background {
      RoundedRectangle(cornerRadius: OnboardingLayout.cardRadius, style: .continuous)
        .fill(OnboardingInk.groupFill.style)
        .shadow(color: OnboardingInk.cardShadow.color, radius: 10, y: 3)
    }
  }
}
