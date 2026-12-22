import Foundation

public nonisolated enum UrlSource: Hashable, Sendable, CaseIterable {
  case typed
  case pasted
  case deepLinkSigned
  case deepLinkUnsigned
  case defaultBrowser
  case shareExtension
  case actionExtension
  case widget
  case intent
  case handoff
  case sync
  case outbox
  case page

  public var isFromAnotherApp: Bool {
    switch self {
    case .deepLinkUnsigned, .defaultBrowser, .shareExtension, .actionExtension, .intent, .handoff, .outbox: true
    case .typed, .pasted, .deepLinkSigned, .widget, .sync, .page: false
    }
  }

  public var isTypedByPerson: Bool { self == .typed || self == .pasted }
}

public nonisolated enum UrlKind: Hashable, Sendable {
  case web
  case `internal`
  case externalApp(scheme: String)
}

public nonisolated struct DisplayUrl: Hashable, Sendable {
  public var text: String
  public var host: String
  public var hostUnicode: String
  public var hostIsLookalike: Bool
  public var isSecure: Bool

  public init(text: String, host: String, hostUnicode: String, hostIsLookalike: Bool, isSecure: Bool) {
    self.text = text
    self.host = host
    self.hostUnicode = hostUnicode
    self.hostIsLookalike = hostIsLookalike
    self.isSecure = isSecure
  }
}

public nonisolated struct ValidatedUrl: Hashable, Sendable {
  public var url: String
  public var kind: UrlKind
  public var fromAnotherApp: Bool
  public var display: DisplayUrl

  public init(url: String, kind: UrlKind, fromAnotherApp: Bool, display: DisplayUrl) {
    self.url = url
    self.kind = kind
    self.fromAnotherApp = fromAnotherApp
    self.display = display
  }
}

public nonisolated struct CoreTab: Hashable, Sendable, Identifiable {
  public var id: String
  public var url: String
  public var title: String
  public var isPrivate: Bool
  public var spaceId: String?
  public var lastActiveMs: Int64

  public init(id: String, url: String, title: String, isPrivate: Bool, spaceId: String? = nil, lastActiveMs: Int64) {
    self.id = id
    self.url = url
    self.title = title
    self.isPrivate = isPrivate
    self.spaceId = spaceId
    self.lastActiveMs = lastActiveMs
  }

  public var hasPage: Bool { !url.isEmpty }
}

public nonisolated struct CoreTabsSnapshot: Hashable, Sendable {
  public var revision: UInt64
  public var tabs: [CoreTab]
  public var selectedId: String?

  public init(revision: UInt64, tabs: [CoreTab], selectedId: String?) {
    self.revision = revision
    self.tabs = tabs
    self.selectedId = selectedId
  }

  public static let empty = CoreTabsSnapshot(revision: 0, tabs: [], selectedId: nil)

  public var selected: CoreTab? { selectedId.flatMap { id in tabs.first { $0.id == id } } }
}

public nonisolated enum CoreTabAction: Hashable, Sendable {
  case open(url: String, isPrivate: Bool, fromAnotherApp: Bool)
  case select(id: String?)
  case close(id: String)
  case closeAll
}

public nonisolated enum CoreEvent: Hashable, Sendable {
  case tabsChanged(revision: UInt64)
  case spacesChanged
  case historyChanged
  case iconsUnlisted
  case bookmarksChanged
  case downloadsChanged
  case settingsChanged
  case outboxIngested(count: UInt32)
  case outboxWaiting(count: UInt32)
  case outboxDropped(refused: UInt32, expired: UInt32)
  case storageProblem(code: StorageCode)
  case resync
}
