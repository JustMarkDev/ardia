#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckGlassCircle<Label: View>: View {
  let size: CGFloat
  let incognito: Bool
  let tint: RGBA?
  @ViewBuilder let label: Label
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    label
      .frame(width: size, height: size)
      .contentShape(.circle)
      .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: true, tint: tint, incognito: incognito), clarity: clarity, in: .circle)
  }
}
#endif
