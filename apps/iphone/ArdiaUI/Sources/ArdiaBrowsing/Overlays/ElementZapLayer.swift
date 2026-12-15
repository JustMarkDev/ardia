#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct ElementZapLayer: View {
  let tab: WebTab
  let geometry: BarGeometry

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    ZStack(alignment: .bottom) {
      if tab.state.isZapping {
        ElementZapBar(tab: tab, maxWidth: geometry.row.width)
          .padding(.bottom, max(geometry.screen.height - geometry.row.maxY, 0))
          .transition(.opacity.combined(with: .offset(y: Spacing.medium)))
      }
    }
    .frame(width: geometry.screen.width, height: geometry.screen.height, alignment: .bottom)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: tab.state.isZapping)
  }
}
#endif
