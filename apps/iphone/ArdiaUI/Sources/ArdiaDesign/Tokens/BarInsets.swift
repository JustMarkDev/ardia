import CoreGraphics

nonisolated public struct BarInsets: Hashable, Sendable {
  public static let control: CGFloat = 48
  public static let squareInset: CGFloat = 16
  public static let concentricGap: CGFloat = 12
  public static let homeIndicatorTop: CGFloat = 13
  public static let homeIndicatorGap: CGFloat = 15
  public static let homeIndicatorClearance: CGFloat = homeIndicatorTop + homeIndicatorGap

  public let edge: CGFloat
  public let bottom: CGFloat
  public let gap: CGFloat
  public let displayCorner: DisplayCorner?

  public init(displayCorner: DisplayCorner?, safeBottom: CGFloat = 0, control: CGFloat = BarInsets.control) {
    self.displayCorner = displayCorner
    let cornerBottom: CGFloat
    if let corner = displayCorner, corner.radius - control / 2 >= Self.squareInset {
      edge = 20
      cornerBottom = 15
      gap = Self.concentricGap
    } else {
      edge = Self.squareInset
      cornerBottom = Self.squareInset
      gap = Self.squareInset
    }
    bottom = max(cornerBottom, Self.homeIndicatorBottom(safeBottom: safeBottom))
  }

  public init(screen size: CGSize, safeBottom: CGFloat = 0, model: String? = nil, control: CGFloat = BarInsets.control) {
    self.init(displayCorner: DisplayCorner.resolve(screen: size, model: model), safeBottom: safeBottom, control: control)
  }

  public static func homeIndicatorBottom(safeBottom: CGFloat) -> CGFloat {
    guard safeBottom.isFinite, safeBottom > 0 else { return 0 }
    return min(safeBottom, homeIndicatorClearance)
  }

  public var isConcentric: Bool { gap == Self.concentricGap }

  public var barCenterFromBottom: CGFloat { bottom + Self.control / 2 }

  public var barTopFromBottom: CGFloat { bottom + Self.control }

  public func sideInset(safeSide: CGFloat) -> CGFloat { safeSide + edge }

  public func sideInsets(safeLeading: CGFloat, safeTrailing: CGFloat) -> (leading: CGFloat, trailing: CGFloat) {
    (sideInset(safeSide: safeLeading), sideInset(safeSide: safeTrailing))
  }
}
