import ArdiaDesign
import Foundation

nonisolated public enum ExternalApp: String, Hashable, Sendable, CaseIterable {
  case phone
  case mail
  case messages
  case faceTime
  case maps
  case appStore
  case other

  public var name: String {
    switch self {
    case .phone: String(localized: "Phone")
    case .mail: String(localized: "Mail")
    case .messages: String(localized: "Messages")
    case .faceTime: String(localized: "FaceTime")
    case .maps: String(localized: "Maps")
    case .appStore: String(localized: "App Store")
    case .other: String(localized: "Another App")
    }
  }
}

nonisolated public enum LinkRoute: Hashable, Sendable {
  case web
  case download
  case external(ExternalApp)
  case blocked
}

nonisolated public struct NavigationRequest: Hashable, Sendable {
  public var url: URL?
  public var isMainFrame: Bool
  public var shouldDownload: Bool
  public var isUserInitiated: Bool
  public var isPrivate: Bool
  public var isLinkTap: Bool
  public var isRedirect: Bool

  public init(
    url: URL?, isMainFrame: Bool, shouldDownload: Bool = false, isUserInitiated: Bool = false, isPrivate: Bool = false, isLinkTap: Bool = false,
    isRedirect: Bool = false
  ) {
    self.url = url
    self.isMainFrame = isMainFrame
    self.shouldDownload = shouldDownload
    self.isUserInitiated = isUserInitiated
    self.isPrivate = isPrivate
    self.isLinkTap = isLinkTap
    self.isRedirect = isRedirect
  }
}

nonisolated public enum NavigationPolicy {
  public static let longestUrl = 32 * 1024
  static let webSchemes: Set<String> = ["http", "https"]
  static let scriptSchemes: Set<String> = ["javascript", "vbscript"]
  static let localSchemes: Set<String> = ["data", "blob", "file"]
  static let allowedAboutPages: Set<String> = ["about:blank", "about:srcdoc"]
  static let appStoreHosts: Set<String> = ["apps.apple.com", "itunes.apple.com"]
  static let ownSchemes: Set<String> = AppIdentity.knownURLSchemes

  public static func route(_ request: NavigationRequest) -> LinkRoute {
    guard let url = request.url, let scheme = url.scheme?.lowercased() else { return .blocked }
    guard url.absoluteString.utf8.count <= longestUrl else { return .blocked }
    if scriptSchemes.contains(scheme) { return request.isMainFrame ? .blocked : .web }
    if localSchemes.contains(scheme) { return local(scheme: scheme, request: request) }
    if scheme == "about" {
      return allowedAboutPages.contains(url.absoluteString.lowercased()) || !request.isMainFrame ? .web : .blocked
    }
    if webSchemes.contains(scheme) {
      if request.shouldDownload { return .download }
      if request.isMainFrame, request.isUserInitiated, scheme == "https",
        let host = url.host()?.lowercased(), appStoreHosts.contains(host)
      {
        return .external(.appStore)
      }
      return .web
    }
    guard request.isMainFrame else { return .blocked }
    if ownSchemes.contains(scheme), request.isPrivate { return .blocked }
    if let app = knownApp(scheme) { return .external(app) }
    return request.isUserInitiated ? .external(.other) : .blocked
  }

  public static func triesAppFirst(_ request: NavigationRequest, from page: URL?) -> Bool {
    guard request.isMainFrame, request.isLinkTap, !request.isRedirect, !request.isPrivate, route(request) == .web,
      let url = request.url, url.scheme?.lowercased() == "https",
      let target = url.host(percentEncoded: false)?.lowercased(), !target.isEmpty,
      let current = page?.host(percentEncoded: false)?.lowercased(), !current.isEmpty
    else { return false }
    return PageHost.registrable(target) != PageHost.registrable(current)
  }

  public static func isWebPage(_ url: URL?) -> Bool {
    guard let scheme = url?.scheme?.lowercased() else { return false }
    return webSchemes.contains(scheme)
  }

  public static func pageLink(_ text: String) -> URL? {
    guard text.utf8.count <= longestUrl, let url = URL(string: text), isWebPage(url), url.host()?.isEmpty == false else { return nil }
    return url
  }

  static func local(scheme: String, request: NavigationRequest) -> LinkRoute {
    if request.isMainFrame {
      return request.shouldDownload && scheme != "file" ? .download : .blocked
    }
    return scheme == "file" ? .blocked : .web
  }

  static func knownApp(_ scheme: String) -> ExternalApp? {
    switch scheme {
    case "tel", "telprompt": .phone
    case "mailto": .mail
    case "sms", "imessage": .messages
    case "facetime", "facetime-audio": .faceTime
    case "maps": .maps
    case "itms-apps", "itms-appss", "itms", "itmss": .appStore
    default: nil
    }
  }
}
