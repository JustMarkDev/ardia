import CoreGraphics

nonisolated public struct BarInsets: Hashable, Sendable {
  public static let control: CGFloat = 48
  public static let squareInset: CGFloat = 16
  public static let concentricGap: CGFloat = 8

  public let edge: CGFloat
  public let bottom: CGFloat
  public let gap: CGFloat
  public let displayCorner: DisplayCorner?

  public init(displayCorner: DisplayCorner?, control: CGFloat = BarInsets.control) {
    self.displayCorner = displayCorner
    if let corner = displayCorner, corner.radius - control / 2 >= Self.squareInset {
      edge = 20
      bottom = 15
      gap = Self.concentricGap
    } else {
      edge = Self.squareInset
      bottom = Self.squareInset
      gap = Self.squareInset
    }
  }

  public init(screen size: CGSize, model: String? = nil, control: CGFloat = BarInsets.control) {
    self.init(displayCorner: DisplayCorner.resolve(screen: size, model: model), control: control)
  }

  public var isConcentric: Bool { gap == Self.concentricGap }

  public var barCenterFromBottom: CGFloat { bottom + Self.control / 2 }

  public var barTopFromBottom: CGFloat { bottom + Self.control }

  public func sideInset(safeSide: CGFloat) -> CGFloat { safeSide + edge }
}
