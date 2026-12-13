#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckSpaceDots: View {
  let spaces: [DeckSpace]
  let current: Int
  let dark: Bool

  var body: some View {
    HStack(spacing: Spacing.tight) {
      ForEach(Array(spaces.enumerated()), id: \.element.id) { index, space in
        let ink = RGBA(SpaceInk.accent(for: space.look, dark: dark).glyph).color
        Circle()
          .fill(ink)
          .frame(width: index == current ? 8 : 7, height: index == current ? 8 : 7)
          .opacity(index == current ? 1 : 0.35)
      }
    }
    .frame(height: 12)
    .accessibilityHidden(true)
  }
}
#endif
