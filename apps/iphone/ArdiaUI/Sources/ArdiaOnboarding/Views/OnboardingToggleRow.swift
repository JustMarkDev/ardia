import ArdiaDesign
import SwiftUI

struct OnboardingToggleRow: View {
  let title: String
  let isOn: Binding<Bool>

  var body: some View {
    Toggle(title, isOn: isOn)
      .font(.body)
      .tint(ColorRoles.settingsSwitchTint)
      .padding(.horizontal, OnboardingLayout.rowInset)
      .frame(minHeight: OnboardingLayout.rowHeight)
  }
}
