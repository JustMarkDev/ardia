nonisolated public enum DeckCopy {
  public static let undo = "Undo"
  public static let noOpenTabs = "No Open Tabs"
  public static let noIncognitoTabs = "No Incognito Tabs"
  public static let incognitoEmptyMessage = "Incognito tabs aren’t saved to your history or the Archive."
  public static let noResults = "No Results"
  public static let searchTabs = "Search Tabs"
  public static let tabs = "Tabs"
  public static let incognitoTab = "Incognito Tab"
  public static let incognito = "Incognito"
  public static let pinnedToMac = "Pinned to Mac"
  public static let unpinnedFromMac = "Unpinned from Mac"

  public static func closedTabs(_ count: Int) -> String {
    count == 1 ? "Closed 1 Tab" : "Closed \(count) Tabs"
  }

  public static func movedToSpace(_ name: String) -> String { "Moved to \(name)" }

  public static func noResultsMessage(_ query: String) -> String {
    "Check the spelling or try a new search for “\(query)”."
  }

  public static func sendTo(_ device: String) -> String { "Send to \(device)" }

  public static func deviceSymbol(_ name: String) -> String {
    let lower = name.lowercased()
    if lower.contains("iphone") { return "iphone" }
    if lower.contains("book") { return "laptopcomputer" }
    return "desktopcomputer"
  }
}
