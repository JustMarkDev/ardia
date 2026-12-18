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
        .textRole(.label)
        .multilineTextAlignment(.center)
        .foregroundStyle(tone == .accent ? RGBA(accent.ink).color : SemanticColor.text.color)
        .frame(maxWidth: .infinity, minHeight: OnboardingLayout.secondaryHeight)
    }
    .buttonStyle(.ardiaFilled)
  }
}
