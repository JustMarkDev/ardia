import ArdiaDesign
import SwiftUI

struct OnboardingPrimaryButton: View {
  let title: String
  let action: () -> Void

  @Environment(\.onboardingAccent) private var accent
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    let shape = Capsule()
    Button(action: action) {
      Text(title)
        .textRole(.label)
        .multilineTextAlignment(.center)
        .foregroundStyle(RGBA(accent.onFill).color)
        .padding(.horizontal, Spacing.medium)
        .padding(.vertical, Spacing.small)
        .frame(maxWidth: .infinity, minHeight: OnboardingLayout.primaryHeight)
        .clarityGlass(
          GlassTokens.glass(clarity: clarity, interactive: true, tint: RGBA(accent.fill), incognito: false),
          clarity: clarity,
          in: shape
        )
        .contentShape(shape)
    }
    .buttonStyle(.ardiaFilled)
  }
}
