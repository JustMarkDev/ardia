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
      Color(red: 0xF8 / 255, green: 0xF3 / 255, blue: 0xE1 / 255)
    }
    #else
    Color(red: 0xF8 / 255, green: 0xF3 / 255, blue: 0xE1 / 255)
    #endif
  }
}
