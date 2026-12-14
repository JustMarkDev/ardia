import CoreGraphics
import Foundation
import SwiftUI

nonisolated public struct ScreenSpace: Hashable, Sendable {
  public enum Hinge: String, Hashable, Sendable {
    case none
    case closed
    case partiallyOpen
    case fullyOpen
  }

  public var size: CGSize
  public var safeInsets: EdgeInsets
  public var divisions: [CGRect]
  public var hinge: Hinge

  public init(size: CGSize = .zero, safeInsets: EdgeInsets = EdgeInsets(), divisions: [CGRect] = [], hinge: Hinge = .none) {
    self.size = size
    self.safeInsets = safeInsets
    self.divisions = divisions
    self.hinge = hinge
  }

  public var screen: CGSize {
    CGSize(width: size.width + safeInsets.leading + safeInsets.trailing, height: size.height + safeInsets.top + safeInsets.bottom)
  }

  public var horizontalFold: ScreenLayout.Fold? {
    let band = divisions.first { $0.width > $0.height && $0.width >= size.width * 0.5 }
    return band.map { ScreenLayout.Fold(top: $0.minY + safeInsets.top, bottom: $0.maxY + safeInsets.top) }
  }

  public var isDuo: Bool { hinge != .none }

  public static func == (lhs: ScreenSpace, rhs: ScreenSpace) -> Bool {
    lhs.size == rhs.size && lhs.divisions == rhs.divisions && lhs.hinge == rhs.hinge
      && lhs.safeInsets.top == rhs.safeInsets.top && lhs.safeInsets.leading == rhs.safeInsets.leading
      && lhs.safeInsets.bottom == rhs.safeInsets.bottom && lhs.safeInsets.trailing == rhs.safeInsets.trailing
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(size.width)
    hasher.combine(size.height)
    hasher.combine(hinge)
    hasher.combine(safeInsets.top)
    hasher.combine(safeInsets.leading)
    hasher.combine(safeInsets.bottom)
    hasher.combine(safeInsets.trailing)
    for division in divisions {
      hasher.combine(division.minX)
      hasher.combine(division.minY)
      hasher.combine(division.width)
      hasher.combine(division.height)
    }
  }
}

nonisolated public enum ScreenLayout: Hashable, Sendable {
  case phone
  case wide
  case split(Fold)

  public struct Fold: Hashable, Sendable {
    public var top: CGFloat
    public var bottom: CGFloat

    public init(top: CGFloat, bottom: CGFloat) {
      self.top = top
      self.bottom = bottom
    }
  }

  public static let wideMinimum: CGFloat = 600

  public static func resolve(_ space: ScreenSpace) -> ScreenLayout {
    if space.hinge == .partiallyOpen, let fold = space.horizontalFold {
      return .split(fold)
    }
    if space.hinge != .none {
      return .phone
    }
    if space.size.width >= wideMinimum, space.size.height >= wideMinimum {
      return .wide
    }
    return .phone
  }

  public var name: String {
    switch self {
    case .phone: "phone"
    case .wide: "wide"
    case .split: "split"
    }
  }

  public var fold: Fold? {
    if case .split(let fold) = self { return fold }
    return nil
  }

  public var isDuo: Bool { self != .phone }
}

nonisolated public enum DuoCanvas {
  public enum Mode: String, Hashable, Sendable {
    case wide
    case split

    public init?(argument: String) {
      switch argument.lowercased() {
      case "wide", "open": self = .wide
      case "split", "half": self = .split
      default: return nil
      }
    }
  }

  public static let argument = "ArdiaDuoCanvas"
  public static let openSize = CGSize(width: 669, height: 951)
  public static let foldBand: CGFloat = 20

  public static func mode(defaults: UserDefaults) -> Mode? {
    defaults.string(forKey: argument).flatMap(Mode.init(argument:))
  }

  public static func canvas(for mode: Mode?, fitting screen: CGSize) -> CGSize? {
    guard mode != nil else { return nil }
    let fits = screen.width >= openSize.width && screen.height >= openSize.height
    return fits ? openSize : nil
  }

  public static func forcedLayout(_ mode: Mode?, for space: ScreenSpace) -> ScreenLayout? {
    switch mode {
    case nil: return nil
    case .wide: return .wide
    case .split:
      let height = canvas(for: mode, fitting: space.screen)?.height ?? space.screen.height
      return .split(ScreenLayout.Fold(top: (height - foldBand) / 2, bottom: (height + foldBand) / 2))
    }
  }

  public static func layout(_ space: ScreenSpace, forced mode: Mode?) -> ScreenLayout {
    forcedLayout(mode, for: space) ?? ScreenLayout.resolve(space)
  }
}

nonisolated public enum ScreenLayoutReport {
  public static func line(space: ScreenSpace, forced mode: DuoCanvas.Mode?) -> String {
    let layout = DuoCanvas.layout(space, forced: mode)
    var parts = [
      "layout=\(layout.name)",
      "hinge=\(space.hinge.rawValue)",
      "size=\(number(space.size.width))x\(number(space.size.height))",
      "safe=\(number(space.safeInsets.top)),\(number(space.safeInsets.leading)),\(number(space.safeInsets.bottom)),\(number(space.safeInsets.trailing))",
      "divisions=\(space.divisions.count)",
      "forced=\(mode?.rawValue ?? "none")",
    ]
    if let fold = layout.fold { parts.append("fold=\(number(fold.top))-\(number(fold.bottom))") }
    if let canvas = DuoCanvas.canvas(for: mode, fitting: space.screen) { parts.append("canvas=\(number(canvas.width))x\(number(canvas.height))") }
    return parts.joined(separator: " ")
  }

  private static func number(_ value: CGFloat) -> String {
    value.rounded() == value ? String(Int(value)) : String(format: "%.1f", Double(value))
  }
}

nonisolated extension EnvironmentValues {
  @Entry public var screenLayout: ScreenLayout = .phone
  @Entry public var screenSpace = ScreenSpace()
}
