#if canImport(UIKit)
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
      fullscreen: page.isFullscreen
    )
    Rectangle()
      .fill(color.map { Color(rgb: $0) } ?? .clear)
      .frame(height: height)
      .frame(maxHeight: .infinity, alignment: .top)
      .animation(.easeOut(duration: 0.2), value: color)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }
}
#endif
