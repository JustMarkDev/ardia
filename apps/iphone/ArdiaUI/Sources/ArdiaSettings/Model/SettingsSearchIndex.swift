import ArdiaShell
import Foundation

public struct SettingsSearchIndex: SettingsSearching {
  private let rows: [SettingsRootRow]

  public init(services: any SettingsServices, includeCustomLists: Bool = false) {
    let offers = services.offers
    let engines = services.syncedEngine ?? services.engines.map(\.name).joined(separator: " ")
    let notifications = services.notifications.kinds(offers).map(\.title).joined(separator: " ")
    var nested = [
      SettingsRootRow(page: .defaultBrowser),
      SettingsRootRow(page: .airTraffic, keywords: "links rules spaces incognito"),
      SettingsRootRow(page: .notifications, keywords: "alerts " + notifications),
      SettingsRootRow(page: .clearData, keywords: "privacy delete history cookies cache archived tabs time range"),
      SettingsRootRow(page: .whatsSent, keywords: "privacy telemetry anonymous usage stats analytics crashes"),
      SettingsRootRow(page: .about, keywords: "version build release notes source code"),
      SettingsRootRow(page: .licenses),
      SettingsRootRow(page: .theme, keywords: "edit colors brightness direction intensity pass-through blur noise texture effects"),
      SettingsRootRow(page: .appIcon),
      SettingsRootRow(page: .searchEngine, keywords: engines),
      SettingsRootRow(page: .siteSearches, keywords: "add custom shortcuts keywords"),
      SettingsRootRow(page: .filterLists, keywords: "content blockers update add restore defaults"),
      SettingsRootRow(page: .trustedSites, keywords: "exceptions allowlist"),
      SettingsRootRow(page: .myFilters, keywords: "custom rules filter syntax"),
    ]
    if offers.sync {
      let sync = services.sync
      if (!sync.isEnabled && sync.attention == .none) || sync.attention == .phrase || sync.attention == .reset {
        nested.append(SettingsRootRow(page: .syncConnect, keywords: "pair scan QR code"))
        nested.append(SettingsRootRow(page: .syncWords, keywords: "enter 24 words"))
      }
    }
    for list in services.filterLists where includeCustomLists || !list.isCustom {
      nested.append(SettingsRootRow(page: .filterList(list.id), keywords: list.group, label: list.title))
    }
    let pages = SettingsRootRow.rows(offers) + nested.filter {
      $0.page.isOffered(offers) && ($0.page != .theme || services.themes != nil)
    }
    rows = pages + SettingsItem.allCases.filter { $0.isShown(in: services) }.map(SettingsRootRow.init)
  }

  public func suggestions(for query: String) -> [SettingsSearchResult] {
    let settings = String(localized: "Settings")
    if settings.localizedStandardRange(of: query)?.lowerBound == settings.startIndex {
      return [SettingsSearchResult(page: nil, title: settings, path: nil, systemImage: "gearshape.fill")]
    }
    return matches(query).prefix(2).map {
      SettingsSearchResult(page: $0.route, title: $0.title, path: $0.path, systemImage: $0.systemImage)
    }
  }

  func matches(_ query: String) -> [SettingsRootRow] {
    var terms = query.split(whereSeparator: \.isWhitespace).map(String.init)
    if terms.count > 1, terms[0].localizedCaseInsensitiveCompare(String(localized: "Settings")) == .orderedSame {
      terms.removeFirst()
    }
    guard !terms.isEmpty else { return [] }
    let phrase = terms.joined(separator: " ")
    var exact: [SettingsRootRow] = []
    var titles: [SettingsRootRow] = []
    var related: [SettingsRootRow] = []
    for row in rows {
      let title = row.title
      var titleOnly = true
      var unmatched: [String] = []
      for term in terms where !title.localizedStandardContains(term) {
        titleOnly = false
        if !row.keywords.localizedStandardContains(term) { unmatched.append(term) }
      }
      if titleOnly, title.compare(phrase, options: [.caseInsensitive, .diacriticInsensitive]) == .orderedSame {
        exact.append(row)
      } else if titleOnly {
        titles.append(row)
      } else if unmatched.count < terms.count && unmatched.allSatisfy({ row.path.localizedStandardContains($0) }) {
        related.append(row)
      }
    }
    return exact + titles + related
  }
}
