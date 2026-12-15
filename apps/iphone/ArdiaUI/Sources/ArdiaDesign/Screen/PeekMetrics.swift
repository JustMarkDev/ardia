import CoreGraphics
import SwiftUI

nonisolated public enum PeekMetrics {
  public static let margin: CGFloat = Spacing.small
  public static let duoMargin: CGFloat = Spacing.tight
  public static let maxWidth: CGFloat = 640
  public static let headerHeight: CGFloat = 52
  public static let restScale: CGFloat = 0.94
  public static let restLift: CGFloat = 24
  public static let dismissTravel: CGFloat = 120
  public static let dismissProjection: CGFloat = 260
  public static let scrimOpacity: Double = 0.32
  public static let minimumCorner: CGFloat = CornerTier.card.radius

  public static func cardFrame(region: CGRect, insets: EdgeInsets, margin: CGFloat) -> CGRect {
    guard region.width > 0, region.height > 0 else { return .zero }
    let top = region.minY + max(insets.top, 0) + margin
    let bottom = region.maxY - max(insets.bottom, 0) - margin
    let leading = region.minX + max(insets.leading, 0) + margin
    let trailing = region.maxX - max(insets.trailing, 0) - margin
    let width = min(max(trailing - leading, 0), maxWidth)
    let height = max(bottom - top, 0)
    return CGRect(x: (leading + trailing) / 2 - width / 2, y: top, width: width, height: height)
  }

  public static func corner(outer: CGFloat?, margin: CGFloat) -> CGFloat {
    max(Radius.concentric(outer: outer ?? 0, inset: margin), minimumCorner)
  }

  public static func follow(_ translation: CGFloat, height: CGFloat) -> CGFloat {
    Fling.follow(translation, dimension: max(height, 1))
  }

  public static func dismisses(translation: CGFloat, velocity: CGFloat) -> Bool {
    guard translation > 0 else { return false }
    return translation > dismissTravel || Fling.projected(translation, velocity: velocity) > dismissProjection
  }

  public static func scrim(dragged: CGFloat, height: CGFloat) -> Double {
    guard height > 0 else { return scrimOpacity }
    let share = min(max(dragged / height, 0), 1)
    return scrimOpacity * Double(1 - share)
  }
}

nonisolated public enum PeekInk {
  public static let scrim = Color.black
  public static let shadowRadius: CGFloat = 24
  public static let shadowDrop: CGFloat = 8

  public static func shadow(dark: Bool) -> Color {
    Color.black.opacity(dark ? 0.44 : 0.22)
  }
}
