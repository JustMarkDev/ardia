import ArdiaShell
import Foundation

nonisolated public enum LibrarySwitcherFit {
  public struct Frame: Hashable, Sendable {
    public var x: Double
    public var width: Double

    public init(x: Double, width: Double) {
      self.x = x
      self.width = width
    }
  }

  public static let target: Double = 44
  public static let glyph: Double = 17
  public static let namePadding: Double = 12
  public static let nameGap: Double = 5
  public static let nameSize: Double = 17
  public static let nameScaleCap: Double = 1.3
  public static let nameCharShare: Double = 0.6
  public static let toolbarEdges: Double = 32
  public static let toolbarTrailing: Double = 128
  public static let toolbarGap: Double = 16

  public static var segmentCount: Int { LibrarySection.allCases.count }

  public static func nameScale(_ fontScale: Double) -> Double {
    min(max(fontScale, 1), nameScaleCap)
  }

  public static func showsName(_ name: String, fontScale: Double, segments: Int, budget: Double) -> Bool {
    let nameWidth = Double(name.count) * nameSize * nameScale(fontScale) * nameCharShare
    let selected = namePadding * 2 + glyph + nameGap + nameWidth
    return selected + Double(max(segments - 1, 0)) * target <= budget
  }

  public static func toolbarBudget(windowWidth: Double) -> Double {
    windowWidth - toolbarEdges - toolbarTrailing - toolbarGap
  }

  public static func segment(at x: Double, frames: [Frame?]) -> Int? {
    var nearest: Int?
    var distance = Double.infinity
    for (index, frame) in frames.enumerated() {
      guard let frame else { continue }
      if x >= frame.x && x < frame.x + frame.width { return index }
      let away = min(abs(x - frame.x), abs(x - (frame.x + frame.width)))
      if away < distance {
        nearest = index
        distance = away
      }
    }
    return nearest
  }
}
