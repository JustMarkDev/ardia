import CoreGraphics
#if canImport(UIKit)
import UIKit
#endif

nonisolated struct PageSideInsets: Equatable {
  var top: CGFloat
  var left: CGFloat
  var bottom: CGFloat
  var right: CGFloat

  init(top: CGFloat = 0, left: CGFloat = 0, bottom: CGFloat = 0, right: CGFloat = 0) {
    self.top = top
    self.left = left
    self.bottom = bottom
    self.right = right
  }

  var laysOutInsideSides: Bool { left > 0 || right > 0 }

  func contentTop(wanted: CGFloat) -> CGFloat {
    laysOutInsideSides ? wanted - top : wanted
  }

  var contentBottom: CGFloat {
    laysOutInsideSides ? -bottom : 0
  }
}

#if canImport(UIKit)
extension PageSideInsets {
  init(safeArea: UIEdgeInsets) {
    self.init(top: safeArea.top, left: safeArea.left, bottom: safeArea.bottom, right: safeArea.right)
  }

  var adjustment: UIScrollView.ContentInsetAdjustmentBehavior {
    laysOutInsideSides ? .always : .never
  }

  func contentInset(top wanted: CGFloat) -> UIEdgeInsets {
    UIEdgeInsets(top: contentTop(wanted: wanted), left: 0, bottom: contentBottom, right: 0)
  }
}
#endif
