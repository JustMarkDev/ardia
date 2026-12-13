import ArdiaDesign
import Foundation

nonisolated public enum StartLeading: Hashable, Sendable {
  case tabs
  case spaces
  case archive

  public static func choose(hasTabs: Bool, syncEnabled: Bool) -> StartLeading {
    if hasTabs { return .tabs }
    return syncEnabled ? .spaces : .archive
  }

  public var title: String {
    switch self {
    case .tabs: "Tabs"
    case .spaces: "Spaces"
    case .archive: "Archive"
    }
  }

  public var symbol: String {
    switch self {
    case .tabs: "square.on.square"
    case .spaces: "laptopcomputer"
    case .archive: "archivebox"
    }
  }
}

nonisolated public enum StartPlusMenuItem: Hashable, Sendable {
  case newTab
  case newIncognitoTab
  case reopenClosedTab

  public static func items(incognito: Bool, canReopen: Bool) -> [StartPlusMenuItem] {
    var items: [StartPlusMenuItem] = incognito ? [.newTab, .newIncognitoTab] : [.newIncognitoTab]
    if canReopen { items.append(.reopenClosedTab) }
    return items
  }

  public var title: String {
    switch self {
    case .newTab: "New Tab"
    case .newIncognitoTab: "New Incognito Tab"
    case .reopenClosedTab: "Reopen Closed Tab"
    }
  }

  public var symbol: String {
    switch self {
    case .newTab: "plus"
    case .newIncognitoTab: "eyes"
    case .reopenClosedTab: "arrow.uturn.backward"
    }
  }
}

nonisolated public enum StartIconToy {
  public static let minimumDrag: CGFloat = 6
  public static let reach: CGFloat = 180
  public static let give: CGFloat = 0.72
  public static let tiltDegrees: Double = 10
  public static let liftScale: CGFloat = 1.05
  public static let release = SpringToken(response: 0.55, damping: 0.5)

  public static func offset(for translation: CGSize) -> CGSize {
    CGSize(width: damp(translation.width), height: damp(translation.height))
  }

  public static func tilt(for offset: CGSize) -> Double {
    Double(offset.width / reach) * tiltDegrees
  }

  public static func returnVelocity(offset: CGSize, translation: CGSize, velocity: CGSize) -> Double {
    let moving = CGSize(width: dampedSpeed(velocity.width, at: translation.width), height: dampedSpeed(velocity.height, at: translation.height))
    let span = offset.width * offset.width + offset.height * offset.height
    guard span > 1 else { return 0 }
    return Motion.relativeVelocity(-Double(moving.width * offset.width + moving.height * offset.height) / span.squareRoot(), over: Double(span.squareRoot()))
  }

  static func damp(_ value: CGFloat) -> CGFloat {
    reach * tanh(give * value / reach)
  }

  static func dampedSpeed(_ speed: CGFloat, at value: CGFloat) -> CGFloat {
    let slope = tanh(give * value / reach)
    return give * (1 - slope * slope) * speed
  }
}

nonisolated public enum StartPlusWidth {
  public static let minimum: CGFloat = 77

  public static func width(span: CGFloat, control: CGFloat, gap: CGFloat) -> CGFloat {
    max(minimum, span - 2 * control - 2 * gap)
  }
}
