import ArdiaDesign
import SwiftUI

struct OnboardingSecondaryButton: View {
  enum Tone {
    case accent
    case neutral
  }

  let title: String
  var tone = Tone.accent
  let action: () -> Void

  @Environment(\.onboardingAccent) private var accent

  var body: some View {
    Button(action: action) {
      Text(title)
        .font(.body.weight(.semibold))
        .multilineTextAlignment(.center)
        .foregroundStyle(tone == .accent ? AnyShapeStyle(RGBA(accent.ink).color) : AnyShapeStyle(.primary))
        .frame(maxWidth: .infinity, minHeight: OnboardingLayout.secondaryHeight)
    }
    .buttonStyle(.ardiaFilled)
  }
}
