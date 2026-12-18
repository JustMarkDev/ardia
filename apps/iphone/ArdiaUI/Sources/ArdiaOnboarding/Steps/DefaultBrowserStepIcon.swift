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
          .textRole(.body)
          .foregroundStyle(.white)
          .frame(width: side, height: side)
          .background(RGBA(SettingsTint.neutral).color, in: shape)
      } else {
        Image(systemName: "hand.point.up.left.fill")
          .fixedFont(.init(size: 18, weight: .regular))
          .foregroundStyle(SemanticColor.icon.scheme.style)
          .frame(width: side, height: side)
      }
    }
    .dynamicTypeSize(.large)
    .accessibilityHidden(true)
  }
}
