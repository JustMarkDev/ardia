import ArdiaShell
import Foundation

nonisolated public enum PageMenuRow: Hashable, Sendable {
  case summarize
  case sendTo(SendDevice)
  case sendToDevices([SendDevice])
  case contentBlockers(isOn: Bool, blocked: Int)
  case fillPassword
  case translate(language: String?)
  case print
  case addToHomeScreen
  case siteSettings
  case openInApp
  case openInDefaultBrowser
  case readingList(isSaved: Bool)
  case hideDistractingItems
  case showHiddenItems(count: Int)

  public var title: String {
    switch self {
    case .summarize: String(localized: "Summarize Page")
    case .sendTo(let device): String(localized: "Send to \(device.name)")
    case .sendToDevices: String(localized: "Send to Device")
    case .contentBlockers: String(localized: "Content Blockers")
    case .fillPassword: String(localized: "Fill Password")
    case .translate(let language): language.map { String(localized: "Translate to \($0)") } ?? String(localized: "Translate")
    case .print: String(localized: "Print")
    case .addToHomeScreen: String(localized: "Add to Home Screen")
    case .siteSettings: String(localized: "Site Settings")
    case .openInApp: String(localized: "Open in App")
    case .openInDefaultBrowser: String(localized: "Open in Default Browser")
    case .readingList(let isSaved): isSaved ? String(localized: "Remove from Reading List") : String(localized: "Add to Reading List")
    case .hideDistractingItems: String(localized: "Hide Distracting Items")
    case .showHiddenItems(let count): String(localized: "Show Hidden Items (\(count))")
    }
  }

  public var systemImage: String {
    switch self {
    case .summarize: "sparkles"
    case .sendTo, .sendToDevices: "paperplane"
    case .contentBlockers(let isOn, _): isOn ? "hand.raised" : "hand.raised.slash"
    case .fillPassword: "lock.fill"
    case .translate: "translate"
    case .print: "printer"
    case .addToHomeScreen: "apps.iphone.badge.plus"
    case .siteSettings: "gearshape"
    case .openInApp: "arrow.up.forward.app"
    case .openInDefaultBrowser: "arrow.up.forward.app.fill"
    case .readingList(let isSaved): isSaved ? "eyeglasses.slash" : "eyeglasses"
    case .hideDistractingItems: "eye.slash"
    case .showHiddenItems: "eye"
    }
  }
}
