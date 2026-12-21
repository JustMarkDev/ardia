import ArdiaDesign
import Foundation

public nonisolated enum SystemLink: Hashable, Sendable {
  case search(query: String?)
  case voiceSearch
  case incognito
  case open(url: String)
  case tab(id: String)
  case macTabs
  case inbox
  case downloads

  public static let scheme = AppIdentity.current.urlScheme

  public var host: String {
    switch self {
    case .search: "search"
    case .voiceSearch: "voice"
    case .incognito: "incognito"
    case .open: "open"
    case .tab: "tab"
    case .macTabs: "mac-tabs"
    case .inbox: "inbox"
    case .downloads: "downloads"
    }
  }

  public func url(signedWith key: LinkKey? = nil) -> URL? {
    var components = URLComponents()
    components.scheme = Self.scheme
    components.host = host
    var items: [URLQueryItem] = []
    switch self {
    case .search(let query):
      if let query, !query.isEmpty { items.append(URLQueryItem(name: "q", value: query)) }
    case .open(let target):
      items.append(URLQueryItem(name: "url", value: target))
    case .tab(let id):
      guard LinkRules.isCleanID(id) else { return nil }
      components.path = "/" + id
    case .voiceSearch, .incognito, .macTabs, .inbox, .downloads:
      break
    }
    var encoded = items.map(Self.strictlyEncoded)
    if let key {
      encoded.append(URLQueryItem(name: LinkKey.signatureName, value: key.signature(host: host, path: components.percentEncodedPath, items: encoded)))
    }
    if !encoded.isEmpty { components.percentEncodedQueryItems = encoded }
    guard let url = components.url, url.absoluteString.utf8.count <= LinkRules.longestLink else { return nil }
    return url
  }

  private static func strictlyEncoded(_ item: URLQueryItem) -> URLQueryItem {
    URLQueryItem(name: item.name, value: item.value?.addingPercentEncoding(withAllowedCharacters: queryValueCharacters))
  }

  private static let queryValueCharacters = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~")
}
