import ArdiaDesign
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

struct DefaultBrowserPanel: View {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller
  @Environment(\.openURL) private var openURL
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  var body: some View {
    let listsSteps = Typography.fontScale(for: dynamicTypeSize) >= OnboardingLayout.browserListsStepsAtFontScale
    VStack(spacing: OnboardingLayout.browserColumnGap) {
      VStack(spacing: OnboardingLayout.browserWordsGap) {
        Text(DefaultBrowserCopy.title)
          .textRole(.display).fontDesign(.rounded).bold()
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
          .onboardingHeading(isLive: isLive)
        Text(DefaultBrowserCopy.subtitle)
          .textRole(.body)
          .multilineTextAlignment(.center)
          .fixedSize(horizontal: false, vertical: true)
          .foregroundStyle(OnboardingInk.subtitle.style)
      }
      if listsSteps {
        VStack(alignment: .leading, spacing: Spacing.small) {
          ForEach(DefaultBrowserCopy.numbered(), id: \.self) { line in
            Text(line)
              .textRole(.body)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      } else {
        DefaultBrowserStepsCard()
      }
      VStack(spacing: OnboardingLayout.actionsGap) {
        OnboardingPrimaryButton(title: DefaultBrowserCopy.action, action: openSettings)
        OnboardingSecondaryButton(title: DefaultBrowserCopy.later, tone: .neutral, action: controller.advance)
      }
    }
    .padding(.horizontal, OnboardingLayout.browserColumnInset)
    .padding(.top, OnboardingLayout.browserColumnTop)
    .padding(.top, OnboardingLayout.browserPanelTop)
    .padding(.bottom, OnboardingLayout.browserPanelBottom)
    .frame(maxWidth: .infinity)
    .layoutPriority(1)
    .background {
      UnevenRoundedRectangle(
        topLeadingRadius: OnboardingLayout.browserPanelRadius,
        topTrailingRadius: OnboardingLayout.browserPanelRadius,
        style: .continuous
      )
      .fill(OnboardingInk.groupFill.style)
      .shadow(color: OnboardingInk.floatingShadow.color, radius: 18, y: 4)
      .ignoresSafeArea(edges: .bottom)
    }
  }

  private func openSettings() {
    controller.openDefaultBrowserSettings()
    #if canImport(UIKit)
    if let url = URL(string: UIApplication.openDefaultApplicationsSettingsURLString) {
      openURL(url)
    }
    #endif
  }
}
