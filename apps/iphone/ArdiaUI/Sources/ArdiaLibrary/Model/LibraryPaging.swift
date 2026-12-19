import Foundation

nonisolated public enum LibraryPaging {
  public static let flingSpeed: Double = 300

  public static func forward(_ horizontal: Double, rightToLeft: Bool) -> Double {
    rightToLeft ? horizontal : -horizontal
  }

  public static func canBegin(index: Int, count: Int, forward: Double) -> Bool {
    guard forward != 0 else { return false }
    return forward > 0 ? index < count - 1 : index > 0
  }

  public static func position(index: Int, count: Int, travel: Double, width: Double) -> Double {
    guard count > 0 else { return 0 }
    let resting = Double(min(max(index, 0), count - 1))
    guard width > 0, travel.isFinite else { return resting }
    let lower = max(resting - 1, 0)
    let upper = min(resting + 1, Double(count - 1))
    return min(max(resting + travel / width, lower), upper)
  }

  public static func settle(index: Int, count: Int, travel: Double, velocity: Double, width: Double) -> Int {
    guard count > 0 else { return 0 }
    let resting = min(max(index, 0), count - 1)
    let moved = position(index: resting, count: count, travel: travel, width: width) - Double(resting)
    if velocity.isFinite, abs(velocity) >= flingSpeed {
      if velocity > 0 { return moved > 0 ? resting + 1 : resting }
      return moved < 0 ? resting - 1 : resting
    }
    return resting + Int(moved.rounded())
  }
}
