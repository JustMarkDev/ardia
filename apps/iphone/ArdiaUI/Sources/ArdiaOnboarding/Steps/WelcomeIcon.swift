import ArdiaDesign
import SwiftUI

struct WelcomeIcon: View {
  var body: some View {
    let side = OnboardingLayout.welcomeIcon
    let frame = OnboardingLayout.welcomeIconFrame
    AppIconImage(side: side)
      .padding(frame)
      .background(
        OnboardingInk.appIconFill.color,
        in: .rect(cornerRadius: OnboardingLayout.appIconRadius(side: side) + frame, style: .continuous)
      )
      .compositingGroup()
      .shadow(color: OnboardingInk.welcomeIconShadow.color, radius: 24, y: 12)
      .accessibilityHidden(true)
  }
}
