#if os(iOS)
  import SwiftUI

  enum DemoFavicon {
    @MainActor static var image: Image? {
      let renderer = ImageRenderer(
        content: Text(verbatim: "W")
          .font(.system(size: 76, weight: .regular, design: .serif))
          .foregroundStyle(.black)
          .frame(width: 120, height: 120)
          .background(.white)
      )
      renderer.scale = 1
      return renderer.cgImage.map { Image(decorative: $0, scale: 1) }
    }
  }
#endif
