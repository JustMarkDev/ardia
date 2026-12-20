import CoreGraphics

nonisolated public enum Spacing {
  public static let none: CGFloat = 0
  public static let micro: CGFloat = 2
  public static let hairline: CGFloat = 4
  public static let tight: CGFloat = 8
  public static let small: CGFloat = 12
  public static let page: CGFloat = 16
  public static let medium: CGFloat = 20
  public static let large: CGFloat = 24
  public static let section: CGFloat = 32
  public static let scale: [CGFloat] = [none, 1, micro, hairline, tight, small, page, medium, large, section]
}

nonisolated enum SharedColors {
  static let formAccent = SchemeColor(light: RGBA(hex: 0x007AFF), dark: RGBA(hex: 0x0A84FF))
  static let destructive = SchemeColor(light: RGBA(hex: 0xFF3B30), dark: RGBA(hex: 0xFF453A))
}
