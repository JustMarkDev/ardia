import CoreGraphics

nonisolated public enum ToastTokens {
  public static let minHeight: CGFloat = 52
  public static let padding: CGFloat = 12
  public static let spacing: CGFloat = 10
  public static let tileSide: CGFloat = minHeight - 2 * padding
  public static let iconSize: CGFloat = 15
  public static let textSpacing: CGFloat = 1
  public static let firstLineCenter: CGFloat = 5
  public static let barGap: CGFloat = 8
  public static let miniPlayerLift: CGFloat = 66
  public static let keyboardTopGap: CGFloat = 4
  public static let maximumCorner: CGFloat = 26
  public static let minimumCorner: CGFloat = 16
  public static let actionMinHeight: CGFloat = 28
  public static let actionVerticalPadding: CGFloat = 5
  public static let actionHorizontalPadding: CGFloat = 12
  public static let enterOffset: CGFloat = 24
  public static let enterScale: CGFloat = 0.92
  public static let exitDrop: CGFloat = 16
  public static let pressedScale: CGFloat = 0.97
  public static let dismissDistance: CGFloat = 24
  public static let dismissProjection: CGFloat = 40
  public static let projectionFactor: CGFloat = 0.499
  public static let upwardResistance: CGFloat = 0.25
  public static let textCrossfade = 0.15

  public static let plate = SchemeColor(light: RGBA(.white, alpha: 0.97), dark: RGBA(red: 38, green: 38, blue: 40, alpha: 0.97))
  public static let border = SchemeColor(light: RGBA(.black, alpha: 0.1), dark: RGBA(.white, alpha: 0.1))
  public static let shadow = SchemeColor(light: RGBA(.black, alpha: 0.14), dark: RGBA(.black, alpha: 0.5))
  public static let shadowRadius: CGFloat = 18
  public static let shadowY: CGFloat = 4
  public static let neutralTile = SchemeColor(light: RGBA(.black, alpha: 0.07), dark: RGBA(.white, alpha: 0.14))

  public static func corner(displayCorner: CGFloat, sideInset: CGFloat) -> CGFloat {
    min(maximumCorner, max(minimumCorner, displayCorner - sideInset))
  }

  public static func innerCorner(_ corner: CGFloat) -> CGFloat {
    Radius.concentric(outer: corner, inset: padding)
  }
}
