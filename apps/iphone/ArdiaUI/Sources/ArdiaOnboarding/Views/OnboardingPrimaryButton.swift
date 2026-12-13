import ArdiaDesign
import SwiftUI

struct OnboardingPrimaryButton: View {
  let title: String
  let action: () -> Void

  @Environment(\.onboardingAccent) private var accent

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: OnboardingLayout.primaryRadius, style: .continuous)
    Button(action: action) {
      Text(title)
        .font(.body.weight(.semibold))
        .multilineTextAlignment(.center)
        .foregroundStyle(RGBA(accent.onFill).color)
        .padding(.horizontal, Spacing.medium)
        .padding(.vertical, Spacing.small)
        .frame(maxWidth: .infinity, minHeight: OnboardingLayout.primaryHeight)
        .background(RGBA(accent.fill).color, in: shape)
        .contentShape(shape)
    }
    .buttonStyle(.ardiaFilled)
  }
}
