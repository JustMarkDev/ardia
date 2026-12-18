import ArdiaDesign
import SwiftUI

struct SharingChoice: View {
  @Environment(OnboardingController.self) private var controller

  var body: some View {
    VStack(spacing: OnboardingLayout.sharingGap) {
      Toggle(isOn: controller.binding(for: .telemetrySharing)) {
        HStack(spacing: Spacing.small) {
          SettingsIconTile(systemImage: "checkmark.shield", tint: SettingsTint.neutral)
          Text("Share anonymous usage stats")
            .textRole(.body)
        }
      }
      .tint(ColorRoles.settingsSwitchTint)
      .padding(.horizontal, OnboardingLayout.rowInset)
      .frame(minHeight: OnboardingLayout.browserStepHeight)
      .background(OnboardingInk.groupFill.style, in: .rect(cornerRadius: Radius.card, style: .continuous))
      Text("Off unless you turn it on. Change it any time in Settings.")
        .textRole(.caption)
        .multilineTextAlignment(.center)
        .foregroundStyle(OnboardingInk.subtitle.style)
    }
  }
}
