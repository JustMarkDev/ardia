import ArdiaDesign
import SwiftUI

struct SyncStep: View {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller
  @Environment(\.onboardingAccent) private var accent

  var body: some View {
    let connected = controller.settings.isSyncConnected
    OnboardingPage(
      title: Text("Every tab, \(Text("anywhere").foregroundStyle(RGBA(accent.ink).color))."),
      subtitle: SyncCopy.subtitle(connected: connected),
      isLive: isLive
    ) {
      SyncScanIllustration(isConnected: connected)
        .scaleEffect(OnboardingLayout.sketchScale)
        .frame(
          width: SyncSketch.frame.width * OnboardingLayout.sketchScale,
          height: SyncSketch.frame.height * OnboardingLayout.sketchScale
        )
    } actions: {
      if connected {
        OnboardingPrimaryButton(title: "Continue", action: controller.advance)
      } else {
        OnboardingPrimaryButton(title: "Connect to Your Mac", action: controller.connectToMac)
        OnboardingSecondaryButton(title: "Not Now", action: controller.advance)
      }
    }
  }
}
