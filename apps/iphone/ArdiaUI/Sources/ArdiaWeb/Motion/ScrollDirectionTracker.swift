import Foundation

nonisolated public enum ScrollDirection: Hashable, Sendable {
  case up
  case down
}

nonisolated public struct ScrollDirectionTracker: Hashable, Sendable {
  public static let projection = 0.12
  public var threshold = 24.0
  public private(set) var direction: ScrollDirection = .up
  private var anchor = 0.0

  public init() {}

  public mutating func offer(offset: Double, contentHeight: Double, viewportHeight: Double, velocity: Double = 0) -> ScrollDirection? {
    guard offset.isFinite, contentHeight.isFinite, viewportHeight.isFinite else { return nil }
    let maxOffset = max(0, contentHeight - viewportHeight)
    if offset <= 0 || maxOffset <= 0 {
      anchor = 0
      return update(.up)
    }
    if offset >= maxOffset - 1 {
      anchor = offset
      return update(.up)
    }
    let projected = velocity.isFinite ? velocity * Self.projection : 0
    let delta = offset - anchor + projected
    if direction == .up ? delta > threshold : delta < -threshold {
      anchor = offset
      return update(delta > 0 ? .down : .up)
    }
    if direction == .down ? delta > 0 : delta < 0 { anchor = offset }
    return nil
  }

  public mutating func reset(offset: Double) {
    direction = .up
    anchor = offset.isFinite ? max(0, offset) : 0
  }

  mutating func reanchor(offset: Double) {
    guard offset.isFinite else { return }
    anchor = max(0, offset)
  }

  private mutating func update(_ next: ScrollDirection) -> ScrollDirection? {
    guard next != direction else { return nil }
    direction = next
    return next
  }
}

nonisolated public struct ScrollMetrics: Hashable, Sendable {
  public let offset: Double
  public let viewport: Double

  public static func measure(
    contentOffsetY: Double,
    boundsHeight: Double,
    adjustedTop: Double,
    adjustedBottom: Double,
    obscuredTop: Double
  ) -> ScrollMetrics {
    let top = max(adjustedTop, obscuredTop)
    return ScrollMetrics(offset: contentOffsetY + top, viewport: boundsHeight - top - adjustedBottom)
  }
}
