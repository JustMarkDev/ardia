import ArdiaShell
import Foundation
import Observation

nonisolated public struct SiteSearchDraft: Hashable, Sendable, Identifiable {
  public var searchID: String?
  public var name: String
  public var keyword: String
  public var url: String
  public var brandColor: String

  public init(searchID: String? = nil, name: String = "", keyword: String = "", url: String = "", brandColor: String = "") {
    self.searchID = searchID
    self.name = name
    self.keyword = keyword
    self.url = url
    self.brandColor = brandColor
  }

  public init(editing search: OmniboxSiteSearch) {
    self.init(searchID: search.id, name: search.name, keyword: search.keyword, url: search.url, brandColor: search.brandColor ?? "")
  }

  public var id: String { searchID ?? SiteSearchDraft.newID }

  public var isNew: Bool { searchID == nil }

  public var canSave: Bool {
    [name, keyword, url].allSatisfy { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
  }

  static let newID = "new"
}

nonisolated public enum SiteSearchCopy {
  public static let title = String(localized: "Site Searches")
  public static let couldNotSave = String(localized: "Ardia couldn’t save this site search. Try again.")
  public static let couldNotRemove = String(localized: "Ardia couldn’t remove this site search. Try again.")
  public static let footer = String(localized: "Type a shortcut and a space in the address bar to search that site.")
  public static let urlFooter = String(localized: "Put %s where your search words go, like https://example.com/search?q=%s.")

  public static func summary(_ count: Int) -> String {
    switch count {
    case 0: String(localized: "None")
    default: count.formatted()
    }
  }
}

@Observable
public final class SiteSearchList {
  public private(set) var searches: [OmniboxSiteSearch] = []
  public private(set) var failure: String?
  @ObservationIgnored private let omnibox: (any OmniboxServices)?

  public init(omnibox: (any OmniboxServices)?) {
    self.omnibox = omnibox
    reload()
  }

  public var isAvailable: Bool { omnibox != nil }

  public func reload() {
    let next = omnibox?.siteSearches() ?? []
    if next != searches { searches = next }
  }

  public func follow(_ events: AsyncStream<CoreEvent>) async {
    for await event in events where Self.reloads(on: event) { reload() }
  }

  public nonisolated static func reloads(on event: CoreEvent) -> Bool {
    switch event {
    case .resync, .settingsChanged: true
    default: false
    }
  }

  public func save(_ draft: SiteSearchDraft) -> String? {
    guard let omnibox else { return OmniboxSiteSearchCopy.unavailable }
    guard draft.canSave else { return nil }
    do throws(CoreError) {
      let result = try omnibox.saveSiteSearch(
        id: draft.searchID,
        name: draft.name.trimmingCharacters(in: .whitespacesAndNewlines),
        keyword: draft.keyword.trimmingCharacters(in: .whitespacesAndNewlines),
        url: draft.url.trimmingCharacters(in: .whitespacesAndNewlines),
        brandColor: draft.brandColor.trimmingCharacters(in: .whitespacesAndNewlines)
      )
      switch result {
      case .saved:
        failure = nil
        reload()
        return nil
      case .refused(let message):
        return message.isEmpty ? SiteSearchCopy.couldNotSave : message
      }
    } catch {
      return SiteSearchCopy.couldNotSave
    }
  }

  @discardableResult
  public func remove(id: String) -> Bool {
    guard let omnibox else { return false }
    do throws(CoreError) {
      let removed = try omnibox.removeSiteSearch(id: id)
      failure = nil
      reload()
      return removed
    } catch {
      failure = SiteSearchCopy.couldNotRemove
      return false
    }
  }

  public func remove(at offsets: IndexSet) {
    let ids = offsets.compactMap { searches.indices.contains($0) ? searches[$0].id : nil }
    for id in ids { remove(id: id) }
  }
}
