import ArdiaDesign
import Foundation

public struct LaunchOptions: Hashable, Sendable {
  public enum Scheme: String, Hashable, Sendable {
    case light
    case dark
  }

  public var demo = false
  public var toast: String?
  public var surface: Surface?
  public var onboarding = false
  public var scheme: Scheme?
  public var sheet: SheetRoute?
  public var incognito = false
  public var search: LaunchSearch?

  public struct LaunchSearch: Hashable, Sendable {
    public var anchor: SearchAnchorID?
    public var query: String
  }

  public init() {}

  public init(arguments: [String]) {
    var values: [String: String] = [:]
    var index = arguments.startIndex
    while index < arguments.endIndex {
      let argument = arguments[index]
      let next = arguments.index(after: index)
      if argument.hasPrefix("-"), argument.count > 1, next < arguments.endIndex, !arguments[next].hasPrefix("-") {
        values[String(argument.dropFirst())] = arguments[next]
        index = arguments.index(after: next)
      } else {
        index = next
      }
    }
    let yes = { (key: String) in values[key].map { ["yes", "true", "1"].contains($0.lowercased()) } ?? false }
    demo = yes("ArdiaDemo")
    toast = values["ArdiaToast"].flatMap { $0.count <= 32 ? $0 : nil }
    surface = values["ArdiaSurface"].flatMap(Surface.init(rawValue:))
    onboarding = yes("ArdiaOnboarding")
    scheme = values["ArdiaColorScheme"].flatMap(Scheme.init(rawValue:))
    sheet = values["ArdiaOpenSheet"].flatMap(Self.sheet(named:))
    incognito = yes("BrowseIncognito")
    let query = values["BrowseQuery"].map { String($0.prefix(256)) }
    let origin = values["ArdiaSearchFrom"]
    if query != nil || origin != nil {
      search = LaunchSearch(anchor: origin.flatMap(Self.searchAnchor(named:)), query: query ?? "")
    }
  }

  static func sheet(named name: String) -> SheetRoute? {
    switch name {
    case "settings": .settings(page: nil)
    case "archive": .archive
    case "spaces": .spaces
    case "history": .library(.history)
    case "bookmarks": .library(.bookmarks)
    case "readingList": .library(.readingList)
    case "downloads": .library(.downloads)
    case "pageMenu": .pageMenu
    case let name where name.hasPrefix("settings:"): settingsPage(String(name.dropFirst("settings:".count)))
    default: nil
    }
  }

  static func settingsPage(_ page: String) -> SheetRoute? {
    guard !page.isEmpty, page.count <= 32, page.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else { return nil }
    return .settings(page: page)
  }

  static func searchAnchor(named name: String) -> SearchAnchorID? {
    switch name {
    case "address": .address
    case "plus": .address
    case "start": .startPlus
    case "deck": .deckPlus
    default: nil
    }
  }

  public func demoToast() -> Toast? {
    switch toast {
    case "copied": .copiedLink()
    case "unsaved": .unsavedChanges()
    case "noTabs": .noOpenTabs()
    case "failed": .downloadFailed(file: "report.pdf", detail: "Check your connection and try again.")
    case "undo": Toast(key: "closed", title: "Closed 3 Tabs", systemImage: "square.on.square", action: Toast.Action(title: "Undo") {})
    default: nil
    }
  }
}
