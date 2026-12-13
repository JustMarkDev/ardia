import CoreGraphics

nonisolated public enum Radius {
  public static let control: CGFloat = 12
  public static let field: CGFloat = 12
  public static let row: CGFloat = 12
  public static let card: CGFloat = 16
  public static let panel: CGFloat = 22
  public static let sheet: CGFloat = 38

  public static func concentric(outer: CGFloat, inset: CGFloat) -> CGFloat {
    guard outer.isFinite, inset.isFinite else { return 0 }
    return max(outer - inset, 0)
  }
}
