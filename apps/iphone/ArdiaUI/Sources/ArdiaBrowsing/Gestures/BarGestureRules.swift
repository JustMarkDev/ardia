import CoreGraphics
import Foundation

nonisolated public enum BarGestureKind: Hashable, Sendable {
  case pager
  case deckPull
  case none
}

nonisolated public enum BarGestureRules {
  public static let pagerBias: CGFloat = 1.1
  public static let pullBias: CGFloat = 1 / pagerBias

  public static func intent(translation: CGSize, pullEnabled: Bool, pagerEnabled: Bool) -> BarGestureKind {
    let across = abs(translation.width)
    let up = -translation.height
    let vertical = abs(translation.height)
    if pagerEnabled, across > vertical * (pullEnabled ? pagerBias : 1) { return .pager }
    if pullEnabled, up > across * pullBias { return .deckPull }
    return .none
  }
}

nonisolated public enum PagerPhysics {
  public static let maximumVelocity: CGFloat = 4000
  public static let projection: CGFloat = 0.15
  public static let opposingTolerance: CGFloat = 240
  public static let rubberReach: CGFloat = 60
  public static let gap: CGFloat = 12
  public static let maximumSteps = 1

  public static func stride(width: CGFloat) -> CGFloat { width + gap }

  public static func rubberBand(_ distance: CGFloat) -> CGFloat {
    let magnitude = rubberReach * (1 - 1 / (abs(distance) / rubberReach + 1))
    return distance < 0 ? -magnitude : magnitude
  }

  public static func constrain(_ offset: CGFloat, stride: CGFloat, before: Int, after: Int) -> CGFloat {
    let upper = CGFloat(max(before, 0)) * stride
    let lower = -CGFloat(max(after, 0)) * stride
    if offset > upper { return upper + rubberBand(offset - upper) }
    if offset < lower { return lower + rubberBand(offset - lower) }
    return offset
  }

  public static func nearest(offset: CGFloat, stride: CGFloat, before: Int, after: Int) -> Int {
    guard stride > 0 else { return 0 }
    return clamp(Int((-offset / stride).rounded()), before: before, after: after)
  }

  public static func landing(offset: CGFloat, velocity: CGFloat, stride: CGFloat, before: Int, after: Int) -> Int {
    guard stride > 0 else { return 0 }
    let speed = min(max(velocity, -maximumVelocity), maximumVelocity)
    let position = -offset / stride
    var steps = Int((-(offset + speed * projection) / stride).rounded())
    if speed > opposingTolerance {
      steps = min(steps, Int(position.rounded(.down)))
      if position > 0 { steps = max(steps, 0) }
    }
    if speed < -opposingTolerance {
      steps = max(steps, Int(position.rounded(.up)))
      if position < 0 { steps = min(steps, 0) }
    }
    let limited = min(max(steps, -maximumSteps), maximumSteps)
    return clamp(limited, before: before, after: after)
  }

  public static func visible(offset: CGFloat, stride: CGFloat, before: Int, after: Int) -> ClosedRange<Int> {
    guard stride > 0, offset != 0 else { return 0...0 }
    let position = -offset / stride
    let low = clamp(min(Int(position.rounded(.down)), 0), before: before, after: after)
    let high = clamp(max(Int(position.rounded(.up)), 0), before: before, after: after)
    return low...high
  }

  private static func clamp(_ steps: Int, before: Int, after: Int) -> Int {
    min(max(steps, -max(before, 0)), max(after, 0))
  }
}
