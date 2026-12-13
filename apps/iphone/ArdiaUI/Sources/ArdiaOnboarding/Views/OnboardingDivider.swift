import ArdiaDesign
import SwiftUI

struct OnboardingDivider: View {
  var inset = OnboardingLayout.rowInset

  var body: some View {
    Divider()
      .padding(.leading, inset)
  }
}
