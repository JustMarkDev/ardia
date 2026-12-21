import ArdiaShell
import ArdiaSystem
import Foundation

public nonisolated struct AppLinkSigner: LinkSigning {
  public let key: LinkKey?

  public init(key: LinkKey?) {
    self.key = key
  }

  public init(store: LinkKeyStore? = .shared) {
    key = store?.loadOrCreate()
  }

  public func isSigned(_ components: URLComponents) -> Bool {
    key?.signs(components) ?? false
  }

  public func link(for request: SystemRequest) -> URL? {
    switch request {
    case .search(let query): SystemLink.search(query: query).url(signedWith: key)
    case .voiceSearch: SystemLink.voiceSearch.url(signedWith: key)
    case .incognito: SystemLink.incognito.url(signedWith: key)
    case .macTabs: SystemLink.macTabs.url(signedWith: key)
    case .tab(let id): SystemLink.tab(id: id).url(signedWith: key)
    case .open(let url): SystemLink.open(url: url).url()
    }
  }
}
