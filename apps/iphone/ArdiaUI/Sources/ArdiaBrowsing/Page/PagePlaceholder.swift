#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct PagePlaceholder: View {
  let page: PageState
  let snapshot: Image?

  var body: some View {
    background
      .overlay(alignment: .top) {
        if let snapshot {
          snapshot.resizable().aspectRatio(contentMode: .fill)
        }
      }
      .clipped()
      .ignoresSafeArea()
      .allowsHitTesting(false)
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(String(localized: "Loading \(page.title.isEmpty ? page.barHost : page.title)"))
  }

  private var themed: RGB? {
    guard let color = page.themeColor, PageTone.luminance(red: color.red, green: color.green, blue: color.blue) < 0.94 else { return nil }
    return color
  }

  private var background: some View {
    Group {
      if let themed {
        Color(rgb: themed)
      } else {
        ColorRoles.canvasSurface.color
      }
    }
  }
}
#endif
