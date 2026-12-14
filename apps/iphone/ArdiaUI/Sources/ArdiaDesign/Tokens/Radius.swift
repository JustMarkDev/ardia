import CoreGraphics
import Foundation

nonisolated public enum CornerTier: String, CaseIterable, Sendable {
  case badge
  case control
  case card
  case panel
  case sheet

  public var radius: CGFloat {
    switch self {
    case .badge: 6
    case .control: 12
    case .card: 16
    case .panel: 22
    case .sheet: 38
    }
  }

  public var title: String {
    switch self {
    case .badge: String(localized: "Badge")
    case .control: String(localized: "Control")
    case .card: String(localized: "Card")
    case .panel: String(localized: "Panel")
    case .sheet: String(localized: "Sheet")
    }
  }
}

nonisolated public enum Radius {
  public static let badge: CGFloat = CornerTier.badge.radius
  public static let control: CGFloat = CornerTier.control.radius
  public static let field: CGFloat = CornerTier.control.radius
  public static let row: CGFloat = CornerTier.control.radius
  public static let card: CGFloat = CornerTier.card.radius
  public static let panel: CGFloat = CornerTier.panel.radius
  public static let sheet: CGFloat = CornerTier.sheet.radius

  public static func concentric(outer: CGFloat, inset: CGFloat) -> CGFloat {
    guard outer.isFinite, inset.isFinite else { return 0 }
    return max(outer - inset, 0)
  }
}
