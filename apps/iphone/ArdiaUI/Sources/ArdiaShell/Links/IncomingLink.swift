import Foundation

nonisolated public enum LinkOrigin: Hashable, Sendable {
  case signedDeepLink
  case unsignedDeepLink
  case defaultBrowser
  case handoff
  case shortcut
  case widget

  public var actsForThePerson: Bool {
    switch self {
    case .signedDeepLink, .shortcut, .widget: true
    case .unsignedDeepLink, .defaultBrowser, .handoff: false
    }
  }

  var urlSource: UrlSource {
    switch self {
    case .signedDeepLink: .deepLinkSigned
    case .unsignedDeepLink: .deepLinkUnsigned
    case .defaultBrowser: .defaultBrowser
    case .handoff: .handoff
    case .shortcut: .intent
    case .widget: .widget
    }
  }
}

nonisolated public enum IncomingLink: Hashable, Sendable {
  case search(query: String?)
  case voiceSearch
  case incognito
  case open(ValidatedUrl)
  case tab(id: String)
  case macTabs
  case inbox
  case downloads

  public var isInbox: Bool { self == .inbox }
}

nonisolated public struct ReceivedLink: Hashable, Sendable {
  public let link: IncomingLink
  public let origin: LinkOrigin

  var needsOpenCore: Bool {
    switch link {
    case .open, .tab: true
    case .search(let query): query != nil && origin.actsForThePerson
    default: false
    }
  }

  public init(link: IncomingLink, origin: LinkOrigin) {
    self.link = link
    self.origin = origin
  }
}

nonisolated public enum LinkRefusal: Error, Hashable, Sendable {
  case tooLong
  case unknownRoute
  case unsupportedScheme
  case badParameter
  case refusedUrl(CoreError)
  case duplicate
}

public nonisolated protocol LinkSigning: Sendable {
  func isSigned(_ components: URLComponents) -> Bool
}

public nonisolated struct UnsignedLinks: LinkSigning {
  public init() {}

  public func isSigned(_ components: URLComponents) -> Bool { false }
}
