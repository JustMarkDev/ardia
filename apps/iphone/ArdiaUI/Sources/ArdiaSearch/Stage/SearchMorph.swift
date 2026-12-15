import ArdiaDesign
import SwiftUI

nonisolated enum SearchMorph {
  static let glyphOut = Motion.glyphOut.animation
  static let glyphIn = Motion.glyphIn.animation
  static let contentOut = Motion.contentOut.animation
  static let companionDelay = 0.12
}

struct MorphFrame: ViewModifier, Animatable {
  var from: CGRect
  var to: CGRect
  var progress: CGFloat

  var animatableData: AnimatablePair<CGFloat, AnimatablePair<CGRect.AnimatableData, CGRect.AnimatableData>> {
    get { AnimatablePair(progress, AnimatablePair(from.animatableData, to.animatableData)) }
    set {
      progress = newValue.first
      from.animatableData = newValue.second.first
      to.animatableData = newValue.second.second
    }
  }

  func body(content: Content) -> some View {
    let frame = SearchGeometry.morphFrame(from: from, to: to, progress: progress)
    content
      .frame(width: frame.width, height: frame.height)
      .position(x: frame.midX, y: frame.midY)
  }
}
