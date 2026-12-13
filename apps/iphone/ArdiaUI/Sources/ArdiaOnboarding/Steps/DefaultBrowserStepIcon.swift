import ArdiaDesign
import SwiftUI

struct DefaultBrowserStepIcon: View {
  let index: Int
  let count: Int

  var body: some View {
    let side = OnboardingLayout.browserStepTile
    let shape = RoundedRectangle(cornerRadius: OnboardingLayout.browserStepTileRadius, style: .continuous)
    Group {
      if index == count - 1 {
        AppIconImage(side: side)
      } else if index == 0 {
        Image(systemName: "gearshape")
          .font(.system(size: 17))
          .foregroundStyle(.white)
          .frame(width: side, height: side)
          .background(RGBA(SettingsTint.neutral).color, in: shape)
      } else {
        Image(systemName: "hand.point.up.left.fill")
          .font(.system(size: 18))
          .foregroundStyle(.secondary)
          .frame(width: side, height: side)
      }
    }
    .accessibilityHidden(true)
  }
}
