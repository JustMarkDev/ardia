import ArdiaDesign
import SwiftUI

struct ZoomFromSource: ViewModifier {
  let source: PresentationSourceID?
  let namespace: Namespace.ID

  func body(content: Content) -> some View {
    #if os(iOS)
    if let source {
      content.navigationTransition(.zoom(sourceID: source, in: namespace))
    } else {
      content
    }
    #else
    content
    #endif
  }
}
