import SwiftUI

nonisolated enum StartDrop {
  static let targetScale: CGFloat = 1.08

  static func isTargeted(_ phase: DropSession.Phase) -> Bool {
    switch phase {
    case .entering, .active: true
    default: false
    }
  }
}

struct StartDropTargeting: ViewModifier {
  @Binding var isTargeted: Bool

  func body(content: Content) -> some View {
    if #available(iOS 27, macOS 27, *) {
      content.onDropSessionUpdated { session in
        let targeted = StartDrop.isTargeted(session.phase)
        if isTargeted != targeted { isTargeted = targeted }
      }
    } else {
      content
    }
  }
}
