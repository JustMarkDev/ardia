import ArdiaShell
import Foundation

nonisolated extension LibrarySection {
  var searchPrompt: String? {
    switch self {
    case .history: String(localized: "Search History")
    case .bookmarks: String(localized: "Search Bookmarks")
    case .readingList: String(localized: "Search Reading List")
    case .downloads: nil
    }
  }
}
