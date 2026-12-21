import ArdiaDesign
import SwiftUI

nonisolated struct PageUncovered: Shape {
  let covers: [DeckTransitionCover]

  func path(in rect: CGRect) -> Path {
    covers.reduce(Path(rect)) { visible, cover in
      visible.subtracting(Path(roundedRect: cover.frame, cornerRadius: cover.corner, style: .continuous))
    }
  }
}
