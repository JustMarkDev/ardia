import Foundation

nonisolated public enum LoginReport: Hashable, Sendable {
  case focus
  case blur
  case submit(armed: String, field: String, username: String, password: String)
  case gone(armed: String, field: String)

  public static let longestUsername = 512
  public static let longestPassword = 4096

  public static func parse(_ body: Any) -> LoginReport? {
    guard let fields = body as? [String: Any], let kind = fields["kind"] as? String else { return nil }
    switch (kind, fields.count) {
    case ("focus", 1): return .focus
    case ("blur", 1): return .blur
    case ("submit", 5):
      guard let armed = token(fields["armed"]), let field = token(fields["field"]),
        let username = text(fields["username"], limit: longestUsername),
        let password = text(fields["password"], limit: longestPassword), !password.isEmpty
      else { return nil }
      return .submit(armed: armed, field: field, username: username, password: password)
    case ("gone", 3):
      guard let armed = token(fields["armed"]), let field = token(fields["field"]) else { return nil }
      return .gone(armed: armed, field: field)
    default:
      return nil
    }
  }

  static func token(_ value: Any?) -> String? {
    guard let text = value as? String, text.utf8.count == 32,
      text.unicodeScalars.allSatisfy({ ("0"..."9").contains($0) || ("a"..."f").contains($0) })
    else { return nil }
    return text
  }

  static func text(_ value: Any?, limit: Int) -> String? {
    guard let text = value as? String, text.utf16.count <= limit else { return nil }
    return text
  }
}

nonisolated public struct LoginOrigin: Hashable, Sendable {
  public static let longest = 300

  public let value: String
  public let host: String

  public init?(url: URL?) {
    guard let url, url.scheme?.lowercased() == "https", let host = url.host(percentEncoded: false)?.lowercased(), !host.isEmpty else { return nil }
    let port = url.port.flatMap { $0 == 443 ? nil : $0 }
    let value = "https://" + host + (port.map { ":\($0)" } ?? "")
    guard value.utf8.count <= Self.longest else { return nil }
    self.value = value
    self.host = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
  }
}

nonisolated public struct SavedLogin: Hashable, Sendable, Identifiable {
  public let id: String
  public let username: String
  public let profile: String

  public init(id: String, username: String, profile: String) {
    self.id = id
    self.username = username
    self.profile = profile
  }
}

nonisolated public struct LoginOffer: Hashable, Sendable {
  public let origin: LoginOrigin
  public let logins: [SavedLogin]

  public static let menuRows = 8

  public var title: String {
    switch logins.count {
    case 1: logins[0].username.isEmpty ? String(localized: "Fill Password") : logins[0].username
    default: String(localized: "\(logins.count) Passwords")
    }
  }
}

nonisolated public struct SaveOffer: Hashable, Sendable {
  public let id: UUID
  public let origin: LoginOrigin
  public let username: String
  public let isUpdate: Bool

  public var title: String { isUpdate ? String(localized: "Update Password?") : String(localized: "Save Password?") }
  public var detail: String { (username.isEmpty ? String(localized: "No username") : username) + " · " + origin.host }
  public var confirm: String { isUpdate ? String(localized: "Update") : String(localized: "Save") }
  public var decline: String { isUpdate ? String(localized: "Not Now") : String(localized: "Never for This Site") }
}

nonisolated public enum SaveDecision: Hashable, Sendable {
  case none
  case save
  case update
}

nonisolated public enum SaveOutcome: Hashable, Sendable {
  case saved
  case cancelled
  case failed
}

@MainActor public protocol LoginVault: AnyObject {
  var offersToSave: Bool { get }
  func logins(for origin: LoginOrigin) async -> [SavedLogin]
  func decide(origin: LoginOrigin, username: String, password: String) async -> SaveDecision
  func save(origin: LoginOrigin, username: String, password: String) async -> SaveOutcome
  func password(for login: SavedLogin, origin: LoginOrigin) async -> String?
}

@MainActor public final class UnconnectedLoginVault: LoginVault {
  public init() {}
  public var offersToSave: Bool { false }
  public func logins(for origin: LoginOrigin) async -> [SavedLogin] { [] }
  public func decide(origin: LoginOrigin, username: String, password: String) async -> SaveDecision { .none }
  public func save(origin: LoginOrigin, username: String, password: String) async -> SaveOutcome { .failed }
  public func password(for login: SavedLogin, origin: LoginOrigin) async -> String? { nil }
}

nonisolated public struct NeverSaveList: Hashable, Sendable {
  public static let longest = 500

  public private(set) var origins: [String] = []

  public init(origins: [String] = []) {
    self.origins = Array(origins.suffix(Self.longest))
  }

  public func contains(_ origin: LoginOrigin) -> Bool { origins.contains(origin.value) }

  public mutating func add(_ origin: LoginOrigin) {
    origins.removeAll { $0 == origin.value }
    origins.append(origin.value)
    if origins.count > Self.longest { origins.removeFirst(origins.count - Self.longest) }
  }
}

nonisolated public struct ReportBudget: Hashable, Sendable {
  public let limit: Int
  public let window: TimeInterval
  private var times: [TimeInterval] = []

  public init(limit: Int, window: TimeInterval) {
    self.limit = limit
    self.window = window
  }

  public mutating func allow(at time: TimeInterval) -> Bool {
    times.removeAll { time - $0 >= window }
    guard times.count < limit else { return false }
    times.append(time)
    return true
  }
}
