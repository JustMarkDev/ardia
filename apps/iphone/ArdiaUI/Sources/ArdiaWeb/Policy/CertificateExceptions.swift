import Foundation

nonisolated public struct UntrustedSite: Hashable, Sendable {
  public let host: String
  public let port: Int
  public let certificate: Data

  public init?(url: URL?, certificate: Data?) {
    guard let url, url.scheme?.lowercased() == "https", let host = url.host()?.lowercased(), !host.isEmpty,
      let certificate, !certificate.isEmpty
    else { return nil }
    self.host = host
    port = url.port ?? 443
    self.certificate = certificate
  }

  public init(host: String, port: Int, certificate: Data) {
    self.host = host.lowercased()
    self.port = port
    self.certificate = certificate
  }
}

nonisolated public struct CertificateExceptions: Hashable, Sendable {
  private struct Key: Hashable, Sendable {
    let site: UntrustedSite
    let isPrivate: Bool
  }

  private var allowed: Set<Key> = []

  public init() {}

  public mutating func allow(_ site: UntrustedSite, isPrivate: Bool) {
    allowed.insert(Key(site: site, isPrivate: isPrivate))
  }

  public func allows(host: String, port: Int, certificate: Data?, isPrivate: Bool) -> Bool {
    guard let certificate, !certificate.isEmpty else { return false }
    return allowed.contains(Key(site: UntrustedSite(host: host, port: port, certificate: certificate), isPrivate: isPrivate))
  }

  public func covers(_ url: URL?, isPrivate: Bool) -> Bool {
    guard let url, url.scheme?.lowercased() == "https", let host = url.host()?.lowercased() else { return false }
    let port = url.port ?? 443
    return allowed.contains { $0.isPrivate == isPrivate && $0.site.host == host && $0.site.port == port }
  }

  public mutating func forgetPrivate() {
    allowed = allowed.filter { !$0.isPrivate }
  }
}
