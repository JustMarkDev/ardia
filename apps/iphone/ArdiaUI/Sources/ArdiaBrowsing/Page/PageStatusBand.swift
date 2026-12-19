#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct PageStatusBand: View {
  let page: PageState
  let height: CGFloat

  var body: some View {
    let color = PageStatusColor.color(
      themeColor: page.themeColor,
      backgroundColor: page.backgroundColor,
      failed: page.failure != nil,
      painted: page.hasPainted,
      fullscreen: page.isFullscreen,
      nightShade: page.isNightShadeActive
    )
    Rectangle()
      .fill(color.map { Color(rgb: $0) } ?? .clear)
      .frame(height: height)
      .frame(maxHeight: .infinity, alignment: .top)
      .animation(Motion.fade, value: color)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }
}
#endif
