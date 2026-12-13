import Foundation

public nonisolated enum ExternalSource: Hashable, Sendable {
  case shareExtension
  case actionExtension
  case widget
  case intent
}

public nonisolated struct CheckedLink: Hashable, Sendable {
  public let url: String
  public let host: String

  public init(url: String, host: String) {
    self.url = url
    self.host = host
  }

  public init?(cleaning text: String) {
    guard let url = WebLink.clean(text) else { return nil }
    self.init(url: url, host: WebLink.host(of: url) ?? "")
  }
}

public nonisolated protocol ExternalLinkGate: Sendable {
  func check(_ text: String, source: ExternalSource) -> CheckedLink?
}

public nonisolated struct SwiftLinkGate: ExternalLinkGate {
  public init() {}

  public func check(_ text: String, source: ExternalSource) -> CheckedLink? {
    CheckedLink(cleaning: text)
  }
}
