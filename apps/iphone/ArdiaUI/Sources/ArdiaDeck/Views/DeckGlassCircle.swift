#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckGlassCircle<Label: View>: View {
  let size: CGFloat
  let incognito: Bool
  let tint: RGBA?
  @ViewBuilder let label: Label

  var body: some View {
    label
      .frame(width: size, height: size)
      .contentShape(.circle)
      .glassEffect(GlassTokens.glass(interactive: true, tint: tint, incognito: incognito), in: .circle)
  }
}
#endif
