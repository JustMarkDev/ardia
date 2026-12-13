import SwiftUI

struct HeadingFocus: ViewModifier {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller
  @AccessibilityFocusState private var isFocused: Bool

  func body(content: Content) -> some View {
    content
      .accessibilityAddTraits(.isHeader)
      .accessibilityFocused($isFocused)
      .task(id: [isLive ? 1 : 0, controller.headingFocusRequest]) {
        guard isLive else { return }
        try? await Task.sleep(for: OnboardingMotion.headingFocusDelay)
        guard !Task.isCancelled else { return }
        isFocused = true
      }
  }
}

extension View {
  func onboardingHeading(isLive: Bool) -> some View {
    modifier(HeadingFocus(isLive: isLive))
  }
}
