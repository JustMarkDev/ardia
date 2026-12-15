import ArdiaShell
import CoreGraphics
import Foundation
import Observation

nonisolated public enum StartShelfLayout {
  public static let markShare: CGFloat = 0.5
  public static let markFloor: CGFloat = 220
  public static let articleWidth: CGFloat = 196
  public static let tileSide: CGFloat = 60
  public static let tileWidth: CGFloat = 76
  public static let faviconSize: CGFloat = 22

  public static func markHeight(available: CGFloat) -> CGFloat {
    max(markFloor, available * markShare)
  }

  public static func shown(_ sections: [StartSection], items: [StartSection: [StartShelfItem]]) -> [StartSection] {
    sections.filter { !(items[$0] ?? []).isEmpty }
  }
}

nonisolated struct StartShelfKey: Hashable, Sendable {
  var sections: [StartSection]
  var revision: UInt64
  var sheetOpen: Bool
}

@Observable
final class StartShelfModel {
  private(set) var items: [StartSection: [StartShelfItem]] = [:]

  func load(from source: (any StartShelfSource)?, sections: [StartSection]) async {
    guard let source, !sections.isEmpty else {
      if !items.isEmpty { items = [:] }
      return
    }
    var next: [StartSection: [StartShelfItem]] = [:]
    for section in sections {
      next[section] = await source.items(for: section, limit: section.limit)
      guard !Task.isCancelled else { return }
    }
    if next != items { items = next }
  }

  func shown(_ sections: [StartSection]) -> [StartSection] {
    StartShelfLayout.shown(sections, items: items)
  }
}
