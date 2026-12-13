import CoreGraphics

nonisolated public enum HitTarget {
  public static let minimum: CGFloat = 44
  public static let control: CGFloat = 48

  public static func outset(forVisual side: CGFloat) -> CGFloat {
    max((minimum - side) / 2, 0)
  }
}
