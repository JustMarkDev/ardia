import ArdiaShell
import Foundation

nonisolated public struct PictureInPictureReturn: Sendable {
  public static let window: TimeInterval = 1.5

  private var ended: (tabID: String, at: TimeInterval)?
  private var inFront = true

  public init() {}

  public mutating func resignedActive() {
    inFront = false
  }

  public mutating func becameActive(at now: TimeInterval) -> String? {
    inFront = true
    guard let ended, now - ended.at <= Self.window else { return nil }
    self.ended = nil
    return ended.tabID
  }

  public mutating func ended(_ tabID: String, stillPlaying: Bool, at now: TimeInterval) -> String? {
    guard stillPlaying else {
      ended = nil
      return nil
    }
    if inFront {
      ended = nil
      return tabID
    }
    ended = (tabID, now)
    return nil
  }
}

extension AppModel {
  func returnFromPictureInPicture(to id: String) {
    guard let tab = tabs.tabs.first(where: { $0.id == id }), tab.hasPage else { return }
    if tabs.selectedId != id {
      guard selectTab(id: id) else { return }
    } else if shell.surface != .browsing || shell.search != nil {
      send(.showSelectedTab(hasPage: true))
    }
    isIncognito = tab.isPrivate
    revealSelectedPage()
  }
}
