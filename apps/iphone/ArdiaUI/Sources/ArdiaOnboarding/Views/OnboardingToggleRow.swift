import ArdiaDesign
import SwiftUI

struct OnboardingToggleRow: View {
  let title: String
  let isOn: Binding<Bool>

  var body: some View {
    Toggle(title, isOn: isOn)
      .textRole(.body)
      .padding(.horizontal, OnboardingLayout.rowInset)
      .frame(minHeight: OnboardingLayout.rowHeight)
  }
}
