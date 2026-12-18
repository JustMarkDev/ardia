#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  enum DemoFavicon {
    @MainActor static var image: Image? {
      let renderer = ImageRenderer(
        content: Text(verbatim: "W")
          .fixedFont(.init(size: 76, weight: .regular))
          .fontDesign(.serif)
          .dynamicTypeSize(.large)
          .foregroundStyle(.black)
          .frame(width: 120, height: 120)
          .background(.white)
      )
      renderer.scale = 1
      return renderer.cgImage.map { Image(decorative: $0, scale: 1) }
    }
  }
#endif
