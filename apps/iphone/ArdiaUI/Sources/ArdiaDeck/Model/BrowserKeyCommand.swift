import SwiftUI

nonisolated public enum BrowserKeyCommand: Hashable, Sendable, Identifiable {
  case newTab
  case newIncognitoTab
  case openLocation
  case closeTab
  case reopenClosedTab
  case reload
  case find
  case back
  case forward
  case showTab(Int)
  case showAllTabs

  public static let tabNumbers = Array(1...9)

  public var id: String { title }

  public var title: String {
    switch self {
    case .newTab: String(localized: "New Tab")
    case .newIncognitoTab: String(localized: "New Incognito Tab")
    case .openLocation: String(localized: "Open Location")
    case .closeTab: String(localized: "Close Tab")
    case .reopenClosedTab: String(localized: "Reopen Closed Tab")
    case .reload: String(localized: "Reload Page")
    case .find: String(localized: "Find on Page")
    case .back: String(localized: "Back")
    case .forward: String(localized: "Forward")
    case .showTab(let number): number >= 9 ? String(localized: "Show Last Tab") : String(localized: "Show Tab \(number)")
    case .showAllTabs: String(localized: "Show All Tabs")
    }
  }

  public var key: KeyEquivalent {
    switch self {
    case .newTab: "t"
    case .newIncognitoTab: "n"
    case .openLocation: "l"
    case .closeTab: "w"
    case .reopenClosedTab: "t"
    case .reload: "r"
    case .find: "f"
    case .back: "["
    case .forward: "]"
    case .showTab(let number): KeyEquivalent(Character(String(min(max(number, 1), 9))))
    case .showAllTabs: "\\"
    }
  }

  public var modifiers: EventModifiers {
    switch self {
    case .newIncognitoTab, .reopenClosedTab, .showAllTabs: [.command, .shift]
    default: .command
    }
  }
}
