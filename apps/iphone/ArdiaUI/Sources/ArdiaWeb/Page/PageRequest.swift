import Foundation

nonisolated public enum PageRequestKind: Hashable, Sendable {
  case alert(message: String)
  case confirm(message: String)
  case prompt(message: String, defaultText: String)
  case openExternal(url: URL, app: ExternalApp)
  case httpAuthentication(realm: String?, isProxy: Bool, failedBefore: Bool, isSecure: Bool)
  case capture(camera: Bool, microphone: Bool)
  case location
  case download(fileName: String, canView: Bool)
}

nonisolated public enum PageRequestAnswer: Sendable {
  case accepted
  case declined
  case viewed
  case text(String)
  case credential(user: String, password: String)
}

nonisolated public enum PageRequestField: Hashable, Sendable {
  case text(defaultValue: String)
  case credentials
}

nonisolated public struct PageRequestCopy: Hashable, Sendable {
  public var title: String
  public var message: String?
  public var field: PageRequestField?
  public var cancel: String?
  public var confirm: String
  public var alternative: String?

  public static let longestMessage = 1000
  public static let longestTitleHost = 253

  public static func make(_ kind: PageRequestKind, host: String) -> PageRequestCopy {
    let host = clean(host, limit: longestTitleHost)
    let pageTitle = host.isEmpty ? String(localized: "This Page Says") : host
    let cancel = String(localized: "Cancel")
    let ok = String(localized: "OK")
    switch kind {
    case .alert(let message):
      return PageRequestCopy(title: pageTitle, message: clean(message), field: nil, cancel: nil, confirm: ok)
    case .confirm(let message):
      return PageRequestCopy(title: pageTitle, message: clean(message), field: nil, cancel: cancel, confirm: ok)
    case .prompt(let message, let defaultText):
      return PageRequestCopy(
        title: pageTitle, message: clean(message), field: .text(defaultValue: clean(defaultText)), cancel: cancel, confirm: ok
      )
    case .openExternal(let url, let app):
      let detail = app == .phone ? clean(url.absoluteString.replacingOccurrences(of: "tel:", with: ""), limit: 64) : nil
      return PageRequestCopy(
        title: String(localized: "Open in “\(app.name)”?"), message: detail, field: nil, cancel: cancel, confirm: String(localized: "Open")
      )
    case .httpAuthentication(let realm, let isProxy, let failedBefore, let isSecure):
      let title = isProxy ? String(localized: "Proxy Sign In") : String(localized: "Sign In to “\(host)”")
      let message: String
      if failedBefore {
        message = String(localized: "The user name or password you entered isn’t correct. Try again.")
      } else if !isSecure {
        message = String(localized: "Your password will be sent unencrypted.")
      } else {
        message = String(localized: "Your login information will be sent securely to “\(clean(realm ?? host, limit: 120))”.")
      }
      return PageRequestCopy(title: title, message: message, field: .credentials, cancel: cancel, confirm: String(localized: "Sign In"))
    case .capture(let camera, let microphone):
      let title: String = switch (camera, microphone) {
      case (true, true): String(localized: "“\(host)” Would Like to Access the Camera and Microphone")
      case (true, false): String(localized: "“\(host)” Would Like to Access the Camera")
      default: String(localized: "“\(host)” Would Like to Access the Microphone")
      }
      return PageRequestCopy(title: title, message: nil, field: nil, cancel: String(localized: "Don’t Allow"), confirm: String(localized: "Allow"))
    case .location:
      return PageRequestCopy(
        title: String(localized: "“\(host)” Would Like to Use Your Current Location"), message: nil, field: nil,
        cancel: String(localized: "Don’t Allow"), confirm: String(localized: "Allow")
      )
    case .download(let fileName, let canView):
      return PageRequestCopy(
        title: String(localized: "Download “\(fileName)”?"), message: nil, field: nil, cancel: cancel,
        confirm: String(localized: "Download"), alternative: canView ? String(localized: "View") : nil
      )
    }
  }

  public static func clean(_ text: String, limit: Int = longestMessage) -> String {
    var scalars = String.UnicodeScalarView()
    var kept = 0
    for scalar in text.unicodeScalars {
      guard kept < limit * 4 else { break }
      if scalar != "\n" {
        switch scalar.properties.generalCategory {
        case .control, .format, .privateUse, .unassigned, .surrogate: continue
        default: break
        }
      }
      scalars.append(scalar)
      kept += 1
    }
    let cleaned = String(scalars)
    return cleaned.count > limit ? String(cleaned.prefix(limit - 1)) + "…" : cleaned
  }
}

public final class PageRequest: Identifiable {
  public let id = UUID()
  public let kind: PageRequestKind
  public let host: String
  public let copy: PageRequestCopy
  private var reply: ((PageRequestAnswer) -> Void)?

  public init(kind: PageRequestKind, host: String, reply: @escaping (PageRequestAnswer) -> Void) {
    self.kind = kind
    self.host = host
    copy = PageRequestCopy.make(kind, host: host)
    self.reply = reply
  }

  public var isAnswered: Bool { reply == nil }

  public func answer(_ answer: PageRequestAnswer) {
    guard let reply else { return }
    self.reply = nil
    reply(answer)
  }

  public func cancel() {
    answer(.declined)
  }

  isolated deinit {
    cancel()
  }
}

nonisolated public struct PageRequestLimits: Sendable {
  public static let queued = 8
}
