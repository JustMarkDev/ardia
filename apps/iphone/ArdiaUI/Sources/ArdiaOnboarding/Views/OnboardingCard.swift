import ArdiaDesign
import SwiftUI

struct OnboardingCard<Content: View>: View {
  @Environment(\.glassClarity) private var clarity
  @ViewBuilder let content: Content

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: OnboardingLayout.cardRadius, style: .continuous)
    VStack(spacing: 0) {
      content
    }
    .padding(.vertical, OnboardingLayout.cardInset)
    .clarityGlass(clarity.glass, clarity: clarity, in: shape)
  }
}
