import ArdiaDesign
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

struct AppIconImage: View {
  let side: CGFloat

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: OnboardingLayout.appIconRadius(side: side), style: .continuous)
    Group {
      if let image = Self.bundled {
        image
          .resizable()
          .scaledToFill()
      } else {
        DrawnAppIcon()
      }
    }
    .frame(width: side, height: side)
    .background(OnboardingInk.appIconFill.color)
    .clipShape(shape)
    .accessibilityHidden(true)
  }

  private static let bundled: Image? = {
    #if canImport(UIKit)
    UIImage(named: "AppIconPreview", in: .module, with: nil).map(Image.init(uiImage:))
    #elseif canImport(AppKit)
    Bundle.module.image(forResource: "AppIconPreview").map(Image.init(nsImage:))
    #else
    nil
    #endif
  }()
}
