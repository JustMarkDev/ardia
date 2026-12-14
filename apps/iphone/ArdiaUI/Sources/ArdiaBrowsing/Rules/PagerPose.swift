import CoreGraphics

nonisolated public enum PagerPose {
  public static let parallax: CGFloat = 0.3
  public static let recededScale: CGFloat = 0.92
  public static let recededDim: CGFloat = 0.32
  public static let edgeScale: CGFloat = 0.03

  public struct Pose: Equatable, Sendable {
    public var x: CGFloat
    public var scale: CGFloat
    public var dim: CGFloat
    public var shadow: CGFloat
    public var onTop: Bool
  }

  public static func pose(step: Int, origin: Int, offset: CGFloat, stride: CGFloat, before: Int, after: Int, reduceMotion: Bool) -> Pose {
    let linear = CGFloat(step) * stride + offset
    guard stride > 0, !reduceMotion else { return Pose(x: linear, scale: 1, dim: 0, shadow: 0, onTop: step != origin) }
    let travel = CGFloat(origin) * stride + offset
    let progress = min(abs(travel) / stride, 1)
    guard step == origin else { return Pose(x: linear, scale: 1, dim: 0, shadow: 1 - progress, onTop: true) }
    let neighbour = origin + (travel < 0 ? 1 : -1)
    guard travel != 0, neighbour >= -before, neighbour <= after else {
      let pull = min(abs(travel) / PagerPhysics.rubberReach, 1)
      return Pose(x: travel, scale: 1 - edgeScale * pull, dim: 0, shadow: 0, onTop: false)
    }
    return Pose(x: travel * parallax, scale: 1 - (1 - recededScale) * progress, dim: recededDim * progress, shadow: 0, onTop: false)
  }
}
