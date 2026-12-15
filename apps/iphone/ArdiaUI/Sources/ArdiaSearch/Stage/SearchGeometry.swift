import ArdiaDesign
import CoreGraphics

nonisolated enum SearchGeometry {
  static let fieldBaseHeight: CGFloat = 47.5
  static let fieldMinimumHeight: CGFloat = 45
  static let fieldSideInset: CGFloat = Spacing.page
  static let fieldKeyboardGap: CGFloat = Spacing.tight
  static let fieldLeading: CGFloat = 20.5
  static let fieldTrailing: CGFloat = Spacing.tight
  static let accessorySpacing: CGFloat = Spacing.tight
  static let accessoryGlyph: CGFloat = 20 * SymbolSlot.pointsPerSide
  static let clearGap: CGFloat = Spacing.tight
  static let voiceLead: CGFloat = Spacing.small
  static let companionTop: CGFloat = Spacing.tight
  static let rowsSide: CGFloat = Spacing.page
  static let tuckDrop: CGFloat = 36
  static let hostLeading: CGFloat = 13
  static let noAnchorWidthShare: CGFloat = 0.6
  static let departLift: CGFloat = 120

  static func fieldHeight(fontScale: CGFloat) -> CGFloat {
    max(fieldBaseHeight * min(max(fontScale, 1), DynamicTypeCap.chrome), fieldMinimumHeight)
  }

  static func fieldFrame(container: CGSize, height: CGFloat, bottomInset: CGFloat) -> CGRect {
    CGRect(
      x: fieldSideInset,
      y: container.height - bottomInset - fieldKeyboardGap - height,
      width: max(container.width - 2 * fieldSideInset, 0),
      height: height
    )
  }

  static func leadFrame(anchor: CGRect?, field: CGRect) -> CGRect {
    if let anchor, anchor.width > 0, anchor.height > 0 {
      return anchor
    }
    let width = field.width * noAnchorWidthShare
    return CGRect(x: field.midX - width / 2, y: field.minY + tuckDrop, width: width, height: field.height)
  }

  static func morphFrame(from lead: CGRect, to field: CGRect, progress: CGFloat) -> CGRect {
    CGRect(
      x: lead.minX + (field.minX - lead.minX) * progress,
      y: lead.minY + (field.minY - lead.minY) * progress,
      width: max(lead.width + (field.width - lead.width) * progress, 0),
      height: max(lead.height + (field.height - lead.height) * progress, 0)
    )
  }
}
