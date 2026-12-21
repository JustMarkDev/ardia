import CoreGraphics

nonisolated struct DeckCardOutline: Equatable {
  var size: CGSize
  var scale: CGFloat = 1
  var corner: CGFloat
  var visibleWidth: CGFloat?
  var dim: CGFloat = 0

  func card(in bounds: CGRect) -> CGRect {
    CGRect(
      x: bounds.midX - size.width * scale / 2,
      y: bounds.midY - size.height * scale / 2,
      width: size.width * scale,
      height: size.height * scale
    )
  }

  func visible(in bounds: CGRect) -> CGRect {
    let card = card(in: bounds)
    let width = visibleWidth.map { min(max($0, 1), card.width) } ?? card.width
    return CGRect(x: card.minX, y: card.minY, width: width, height: card.height)
  }

  func radius(width: CGFloat) -> CGFloat {
    min(corner * scale, width / 2)
  }
}
