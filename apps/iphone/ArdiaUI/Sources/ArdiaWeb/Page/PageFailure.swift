import Foundation

nonisolated public struct PageFailure: Hashable, Sendable {
  public enum Kind: Hashable, Sendable {
    case notPrivate
    case offline
    case network
    case crashed
  }

  public var kind: Kind
  public var title: String
  public var message: String
  public var failingURL: URL?
  public var canVisitAnyway: Bool

  public init(kind: Kind, title: String, message: String, failingURL: URL?, canVisitAnyway: Bool = false) {
    self.kind = kind
    self.title = title
    self.message = message
    self.failingURL = failingURL
    self.canVisitAnyway = canVisitAnyway
  }

  public var symbol: String {
    switch kind {
    case .crashed: "exclamationmark.triangle"
    case .offline: "wifi.slash"
    case .notPrivate, .network: "globe"
    }
  }

  public var retriesWhenOnline: Bool { kind == .offline || kind == .network }

  public static let notPrivateTitle = String(localized: "This Connection Is Not Private")
  public static let couldNotLoadTitle = String(localized: "This Webpage Couldn’t Load")
  public static let crashedTitle = String(localized: "This Webpage Stopped Working")
  public static let defaultMessage = String(localized: "Something went wrong while loading this page. Try again.")
  public static let untrustedDetails = String(
    localized: "Ardia warns you when a website has a certificate that isn’t valid. This may happen if the website is misconfigured or an attacker has compromised your connection."
  )

  public static let crashed = PageFailure(
    kind: .crashed,
    title: crashedTitle,
    message: String(localized: "Reload the page to try again."),
    failingURL: nil
  )

  static let certificateCodes: Set<Int> = [
    NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateNotYetValid,
    NSURLErrorServerCertificateHasUnknownRoot, NSURLErrorSecureConnectionFailed, NSURLErrorClientCertificateRejected,
    NSURLErrorClientCertificateRequired,
  ]

  static let visitableCodes: Set<Int> = [
    NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateNotYetValid,
    NSURLErrorServerCertificateHasUnknownRoot,
  ]

  public static func isIgnored(domain: String, code: Int) -> Bool {
    if domain == NSURLErrorDomain, code == NSURLErrorCancelled { return true }
    if domain == "WebKitErrorDomain", code == 102 || code == 204 { return true }
    return false
  }

  public static func from(domain: String, code: Int, failingURL: URL?, hasCertificate: Bool) -> PageFailure? {
    if isIgnored(domain: domain, code: code) { return nil }
    let host = failingURL?.host()
    guard domain == NSURLErrorDomain else {
      return PageFailure(kind: .network, title: couldNotLoadTitle, message: defaultMessage, failingURL: failingURL)
    }
    if certificateCodes.contains(code) {
      let message: String
      if let host, !host.isEmpty {
        message = String(
          localized: "This website may be impersonating “\(host)” to steal your personal or financial information. You should go back to the previous page."
        )
      } else {
        message = String(
          localized: "This website may be impersonating the site you asked for to steal your personal or financial information. You should go back to the previous page."
        )
      }
      let visitable = visitableCodes.contains(code) && hasCertificate && failingURL?.scheme?.lowercased() == "https"
      return PageFailure(kind: .notPrivate, title: notPrivateTitle, message: message, failingURL: failingURL, canVisitAnyway: visitable)
    }
    switch code {
    case NSURLErrorNotConnectedToInternet, NSURLErrorDataNotAllowed, NSURLErrorInternationalRoamingOff:
      return PageFailure(kind: .offline, title: couldNotLoadTitle, message: String(localized: "Your iPhone isn’t connected to the internet."), failingURL: failingURL)
    case NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed:
      return network(String(localized: "The server can’t be found. Check the address and try again."), failingURL)
    case NSURLErrorTimedOut:
      return network(String(localized: "The server took too long to respond. Try again later."), failingURL)
    case NSURLErrorCannotConnectToHost, NSURLErrorNetworkConnectionLost:
      return network(String(localized: "The server stopped responding. Try again later."), failingURL)
    case NSURLErrorAppTransportSecurityRequiresSecureConnection:
      return network(String(localized: "This page needs a secure connection, and the site doesn’t offer one."), failingURL)
    default:
      return network(defaultMessage, failingURL)
    }
  }

  static func network(_ message: String, _ url: URL?) -> PageFailure {
    PageFailure(kind: .network, title: couldNotLoadTitle, message: message, failingURL: url)
  }
}
