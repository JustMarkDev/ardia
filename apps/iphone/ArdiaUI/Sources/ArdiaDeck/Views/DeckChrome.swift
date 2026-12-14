#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckChrome: View {
  let deck: DeckModel
  let geometry: DeckGeometry
  let onIncognito: () -> Void
  let onNewTab: (Bool) -> Void
  var headerOpacity: CGFloat = 1
  var barOpacity: CGFloat = 1

  @Environment(\.colorScheme) private var scheme
  @State private var dotsShown = false

  var body: some View {
    let side = geometry.insets.sideInset(safeSide: geometry.safeSide)
    let keyboard = geometry.keyboardBottom
    VStack(spacing: 0) {
      DeckHeaderRow(deck: deck, onIncognito: onIncognito)
        .frame(height: HitTarget.minimum)
        .padding(.top, geometry.safeTop + 26 - HitTarget.minimum / 2)
        .opacity(headerOpacity)
      Spacer(minLength: 0)
      if deck.snapshot.spaces.count > 1, deck.side == .normal {
        DeckSpaceDots(spaces: deck.snapshot.spaces, current: deck.aimedSpaceIndex ?? deck.snapshot.currentSpaceIndex, dark: scheme == .dark)
          .opacity(dotsShown ? barOpacity : 0)
          .padding(.bottom, 40 - 24 - 6)
      }
      DeckBottomBar(deck: deck, gap: geometry.insets.gap, onIncognito: onIncognito, onNewTab: onNewTab)
        .opacity(barOpacity)
        .padding(.bottom, keyboard > 0 ? keyboard + geometry.insets.gap : geometry.insets.bottom)
    }
    .padding(.horizontal, side)
    .frame(width: geometry.width, height: geometry.height, alignment: .top)
    .onChange(of: deck.isSpacePaging) { _, paging in
      if paging {
        withAnimation(Motion.fade) { dotsShown = true }
      } else {
        withAnimation(Motion.fade.delay(0.7)) { dotsShown = false }
      }
    }
  }
}
#endif
