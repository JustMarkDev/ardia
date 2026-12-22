import ArdiaCoreKit
import ArdiaShell
import Foundation

nonisolated enum CoreMapping {
  static func source(_ source: ArdiaShell.UrlSource) -> MobileUrlSource {
    switch source {
    case .typed: .typed
    case .pasted: .pasted
    case .deepLinkSigned: .deepLinkSigned
    case .deepLinkUnsigned: .deepLinkUnsigned
    case .defaultBrowser: .defaultBrowser
    case .shareExtension: .shareExtension
    case .actionExtension: .actionExtension
    case .widget: .widget
    case .intent: .intent
    case .handoff: .handoff
    case .sync: .sync
    case .outbox: .outbox
    case .page: .page
    }
  }

  static func display(_ display: MobileDisplayUrl) -> ArdiaShell.DisplayUrl {
    ArdiaShell.DisplayUrl(
      text: display.text,
      host: display.host,
      hostUnicode: display.hostUnicode,
      hostIsLookalike: display.hostIsLookalike,
      isSecure: display.isSecure
    )
  }

  static func validated(_ url: MobileValidatedUrl) -> ArdiaShell.ValidatedUrl {
    let kind: ArdiaShell.UrlKind =
      switch url.kind {
      case .web: .web
      case .internal: .internal
      case .externalApp(let scheme): .externalApp(scheme: scheme)
      }
    return ArdiaShell.ValidatedUrl(url: url.url, kind: kind, fromAnotherApp: url.fromAnotherApp, display: display(url.display))
  }

  static func reason(_ reason: MobileInvalidReason) -> ArdiaShell.InvalidReason {
    switch reason {
    case .empty: .empty
    case .tooLong: .tooLong
    case .controlCharacters: .controlCharacters
    case .blockedScheme: .blockedScheme
    case .unsupportedScheme: .unsupportedScheme
    case .missingHost: .missingHost
    case .malformed: .malformed
    case .internalPageFromOutside: .internalPageFromOutside
    case .notAllowed: .notAllowed
    }
  }

  static func storage(_ code: MobileStorageCode) -> ArdiaShell.StorageCode {
    switch code {
    case .busy: .busy
    case .full: .full
    case .corrupt: .corrupt
    case .newerSchema: .newerSchema
    case .protectedDataUnavailable: .protectedDataUnavailable
    case .io: .io
    case .changeDropped: .changeDropped
    }
  }

  static func sync(_ code: MobileSyncCode) -> ArdiaShell.SyncCode {
    switch code {
    case .wrongPhrase, .badKeys: .wrongPhrase
    case .damaged, .stateUnreadable: .damaged
    case .folderMissing: .folderUnreadable
    case .folderUnavailable: .notConnected
    case .folderTimedOut: .deadline
    case .retired, .refused, .alreadyRunning, .stateUnavailable, .couldNotSave, .noRandom, .folderTooLarge, .failed: .notConnected
    }
  }

  static func error(_ error: MobileError) -> ArdiaShell.CoreError {
    switch error {
    case .InvalidInput(let field, let reason): .invalidInput(field: field, reason: Self.reason(reason))
    case .TooLarge(let field, let limit): .tooLarge(field: field, limit: limit)
    case .OutboxFull(let limit): .tooLarge(field: "outbox", limit: limit)
    case .Storage(let code): .storage(code: storage(code))
    case .Sync(let code): .sync(code: sync(code))
    case .Cancelled: .cancelled
    case .Closed: .closed
    case .Internal(let code): .internal(code: code)
    }
  }

  static func error(folding any: any Error) -> ArdiaShell.CoreError {
    if let shell = any as? ArdiaShell.CoreError { return shell }
    return error(MobileError(folding: any))
  }

  static func tab(_ tab: MobileTab) -> CoreTab {
    CoreTab(id: tab.id, url: tab.url, title: tab.title, isPrivate: tab.isPrivate, spaceId: tab.spaceId, lastActiveMs: tab.lastActiveMs)
  }

  static func snapshot(_ snapshot: TabsSnapshot) -> CoreTabsSnapshot {
    CoreTabsSnapshot(revision: snapshot.revision, tabs: snapshot.open.map(tab) + snapshot.privates.map(tab), selectedId: snapshot.selectedId)
  }

  static func transition(_ transition: CoreTransition) -> MobileTransition {
    switch transition {
    case .typed: .typed
    case .link: .link
    case .backForward: .backForward
    case .formSubmit: .formSubmit
    case .restored: .restored
    case .other: .other
    }
  }

  static func report(_ report: MobileOutboxReport) -> ArdiaShell.OutboxReport {
    ArdiaShell.OutboxReport(
      applied: report.applied,
      delivered: report.delivered,
      waiting: report.waiting,
      refused: report.refused,
      setAside: report.setAside,
      expired: report.expired
    )
  }

  static func suggestion(_ suggestion: Suggestion) -> OmniboxSuggestion {
    switch suggestion {
    case .page(let key, let url, let title, let favicon, let tabId, _, _):
      .page(key: key, url: url, title: title, favicon: favicon, tabId: tabId)
    case .search(let key, let query, let url, let engine, let suggested, let bang):
      .search(key: key, query: query, url: url, engine: engine, suggested: suggested, bang: bang)
    case .calc(let key, let expression, let value, let url):
      .calc(key: key, expression: expression, value: value, url: url)
    }
  }

  static func remote(_ remote: OmniboxRemote) -> RemoteSuggestions {
    RemoteSuggestions(queries: remote.queries, sites: remote.sites.map { RemoteSite(url: $0.url, title: $0.title) })
  }

  static func remote(_ remote: RemoteSuggestions) -> OmniboxRemote {
    OmniboxRemote(queries: remote.queries, sites: remote.sites.map { OmniboxRemoteSite(url: $0.url, title: $0.title) })
  }

  static func event(_ event: MobileEvent) -> ArdiaShell.CoreEvent? {
    switch event {
    case .tabsChanged(let revision, _): .tabsChanged(revision: revision)
    case .historyChanged: .historyChanged
    case .iconsUnlisted: .iconsUnlisted
    case .bookmarksChanged: .bookmarksChanged
    case .downloadsChanged: .downloadsChanged
    case .spacesChanged: .spacesChanged
    case .settingsChanged: .settingsChanged
    case .outboxIngested(let count): .outboxIngested(count: count)
    case .outboxWaiting(let count): .outboxWaiting(count: count)
    case .outboxDropped(let refused, let expired): .outboxDropped(refused: refused, expired: expired)
    case .storageProblem(let code): .storageProblem(code: storage(code))
    case .resync: .resync
    case .syncStatusChanged, .syncViewChanged, .syncNeedsAttention: nil
    }
  }
}
