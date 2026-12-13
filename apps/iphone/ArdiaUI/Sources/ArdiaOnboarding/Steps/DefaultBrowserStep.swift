import ArdiaDesign
import SwiftUI

struct DefaultBrowserStep: View {
  let isLive: Bool

  var body: some View {
    VStack(spacing: 0) {
      LinkBubble()
        .padding(.horizontal, OnboardingLayout.artInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
      DefaultBrowserPanel(isLive: isLive)
    }
  }
}
