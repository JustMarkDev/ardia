import ArdiaDesign
import Foundation

nonisolated public enum Surface: String, Hashable, Sendable, Codable, CaseIterable {
  case start
  case browsing
  case deck
}

nonisolated public enum LibrarySection: String, Hashable, Sendable, Codable, CaseIterable {
  case history
  case bookmarks
  case readingList
  case downloads
}

nonisolated public enum SheetRoute: Hashable, Sendable, Codable, Identifiable {
  case pageMenu
  case settings(page: String?)
  case library(LibrarySection)
  case archive
  case spaces
  case passwordsPicker
  case share(url: String)

  public var id: String {
    switch self {
    case .pageMenu: "pageMenu"
    case .settings(let page): "settings:" + (page ?? "")
    case .library(let section): "library:" + section.rawValue
    case .archive: "archive"
    case .spaces: "spaces"
    case .passwordsPicker: "passwordsPicker"
    case .share(let url): "share:" + url
    }
  }

  public var isRestorable: Bool {
    switch self {
    case .settings, .library, .archive, .spaces: true
    case .pageMenu, .passwordsPicker, .share: false
    }
  }
}

nonisolated public enum CoverRoute: String, Hashable, Sendable, Codable, Identifiable {
  case reader
  case voiceSearch
  case browseForMe
  case scanner

  public var id: String { rawValue }
}

nonisolated public struct SearchSession: Hashable, Sendable {
  public var anchor: SearchAnchorID?
  public var query: String
  public var incognito: Bool

  public init(anchor: SearchAnchorID?, query: String = "", incognito: Bool = false) {
    self.anchor = anchor
    self.query = query
    self.incognito = incognito
  }
}
