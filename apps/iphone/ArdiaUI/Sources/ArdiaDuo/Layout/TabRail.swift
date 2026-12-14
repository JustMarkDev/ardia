import ArdiaDesign
import CoreGraphics
import SwiftUI

nonisolated public enum TabRail {
  public static let minimumStrip: CGFloat = 60
  public static let statusClearance: CGFloat = 108
  public static let item: CGFloat = 44
  public static let pitch: CGFloat = 52
  public static let bottomGap: CGFloat = 12
  public static let glyph: CGFloat = 22

  public static func frame(space: ScreenSpace, layout: ScreenLayout) -> CGRect? {
    guard layout == .phone, space.hinge == .fullyOpen || space.hinge == .partiallyOpen else { return nil }
    let insets = space.safeInsets
    let screen = space.screen
    let strip = max(insets.leading, insets.trailing)
    guard strip >= minimumStrip else { return nil }
    let x = insets.trailing >= insets.leading ? screen.width - strip : 0
    let top = insets.top + statusClearance
    let bottom = screen.height - bottomGap
    guard bottom - top >= item * 2 else { return nil }
    return CGRect(x: x, y: top, width: strip, height: bottom - top)
  }

  public static func capacity(height: CGFloat) -> Int {
    guard height >= item else { return 0 }
    return Int(((height - item) / pitch).rounded(.down)) + 1
  }

  public static func shown<ID: Equatable>(_ tabs: [ID], selected: ID?, capacity: Int) -> [ID] {
    let room = capacity - 1
    guard room > 0 else { return [] }
    guard tabs.count > room else { return tabs }
    let at = selected.flatMap { tabs.firstIndex(of: $0) } ?? 0
    let start = min(max(at - room / 2, 0), tabs.count - room)
    return Array(tabs[start..<(start + room)])
  }
}
