import ArdiaDesign
import SwiftUI

struct AllSetStep: View {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller

  var body: some View {
    let tips = AllSetTips.tips(archive: controller.settings.archiveInterval)
    OnboardingPage(title: Text("You’re all set!"), subtitle: "Happy browsing.", isLive: isLive) {
      OnboardingCard {
        ForEach(tips, id: \.self) { tip in
          Text(tip)
            .font(.body)
            .frame(maxWidth: .infinity, minHeight: OnboardingLayout.rowHeight, alignment: .leading)
            .padding(.horizontal, OnboardingLayout.rowInset)
          if tip != tips.last {
            OnboardingDivider()
          }
        }
      }
    } actions: {
      SharingChoice()
      OnboardingPrimaryButton(title: "Start Browsing", action: controller.finish)
    }
  }
}
