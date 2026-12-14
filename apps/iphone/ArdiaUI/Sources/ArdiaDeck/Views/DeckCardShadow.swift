#if os(iOS)
import SwiftUI
import UIKit

struct DeckCardShadow: UIViewRepresentable {
  static let opacity: Float = 0.16
  static let radius: CGFloat = 18
  static let offset = CGSize(width: -2, height: 4)

  let corner: CGFloat

  func makeUIView(context: Context) -> DeckCardShadowView {
    DeckCardShadowView()
  }

  func updateUIView(_ view: DeckCardShadowView, context: Context) {
    view.corner = corner
  }
}

final class DeckCardShadowView: UIView {
  var corner: CGFloat = 0 {
    didSet {
      if corner != oldValue { setNeedsLayout() }
    }
  }

  private var shapedSize: CGSize?
  private var shapedCorner: CGFloat?

  override init(frame: CGRect) {
    super.init(frame: frame)
    isUserInteractionEnabled = false
    isAccessibilityElement = false
    backgroundColor = .clear
    layer.shadowColor = UIColor.black.cgColor
    layer.shadowOpacity = DeckCardShadow.opacity
    layer.shadowRadius = DeckCardShadow.radius
    layer.shadowOffset = DeckCardShadow.offset
  }

  required init?(coder: NSCoder) {
    return nil
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    guard shapedSize != bounds.size || shapedCorner != corner else { return }
    shapedSize = bounds.size
    shapedCorner = corner
    layer.shadowPath = UIBezierPath(roundedRect: bounds, cornerRadius: corner).cgPath
  }
}
#endif
