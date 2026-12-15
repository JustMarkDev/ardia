import ArdiaDesign
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

struct StartIconImage: View {
  var body: some View {
    #if canImport(UIKit)
    if let image = UIImage(named: "StartAppIcon") {
      Image(uiImage: image).resizable().interpolation(.high)
    } else {
      ColorRoles.appIconFill.color
    }
    #else
    ColorRoles.appIconFill.color
    #endif
  }
}
