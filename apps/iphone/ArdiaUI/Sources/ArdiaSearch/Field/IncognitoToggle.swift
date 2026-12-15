import ArdiaDesign
import SwiftUI

struct IncognitoToggle: View {
  let isOn: Bool
  let showsWord: Bool
  let toggle: () -> Void

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.colorScheme) private var scheme
  @Environment(\.haptics) private var haptics

  var body: some View {
    HStack(spacing: 2) {
      if isOn, showsWord {
        Text("Incognito")
          .font(.system(size: 13, weight: .semibold))
          .foregroundStyle(IncognitoColors.toggleWord.color)
          .lineLimit(1)
          .fixedSize()
          .onTapGesture(perform: flip)
          .accessibilityHidden(true)
          .transition(.opacity.combined(with: .offset(x: reduceMotion ? 0 : 25)))
      }
      Button(action: flip) {
        IncognitoEyes(isOpen: !isOn, size: IncognitoEyes.Size.searchToggle)
          .foregroundStyle(isOn ? AnyShapeStyle(HierarchicalShapeStyle.primary) : AnyShapeStyle(SearchInk.color(SearchInk.tertiary, scheme: scheme, incognito: false)))
          .frame(width: HitTarget.minimum, height: HitTarget.minimum)
          .contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel("Incognito")
      .accessibilityValue(isOn ? "On" : "Off")
      .accessibilityAddTraits(.isToggle)
    }
    .animation(Motion.fade, value: isOn)
  }

  private func flip() {
    haptics?.play(.selection)
    toggle()
  }
}
