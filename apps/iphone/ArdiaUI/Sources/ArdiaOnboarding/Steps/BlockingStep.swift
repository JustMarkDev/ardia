import ArdiaDesign
import SwiftUI

struct BlockingStep: View {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller
  @Environment(\.onboardingAccent) private var accent

  private static let rows: [(key: OnboardingSettingKey, title: String)] = [
    (.blockingAds, "Block Ads"),
    (.blockingTrackers, "Block Trackers"),
    (.blockingCookieBanners, "Block Cookie Banners"),
  ]

  var body: some View {
    OnboardingPage(
      title: Text("Never see another \(Text("ad").foregroundStyle(RGBA(accent.ink).color))."),
      subtitle: "Trackers and cookie banners too.",
      hero: "hand.raised",
      isLive: isLive
    ) {
      OnboardingCard {
        ForEach(Self.rows, id: \.key) { row in
          OnboardingToggleRow(title: row.title, isOn: controller.binding(for: row.key))
          if row.key != Self.rows.last?.key {
            OnboardingDivider()
          }
        }
      }
    } actions: {
      OnboardingPrimaryButton(title: "Continue", action: controller.advance)
    }
  }
}
