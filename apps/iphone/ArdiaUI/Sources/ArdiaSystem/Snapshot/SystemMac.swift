import Foundation

public nonisolated struct SystemMac: Codable, Hashable, Identifiable, Sendable {
  public static let nameLimit = 64

  public var id: String
  public var name: String
  public var lastSeenMs: Int64?

  public init(id: String, name: String, lastSeenMs: Int64? = nil) {
    self.id = id
    self.name = name
    self.lastSeenMs = lastSeenMs
  }

  public var symbol: String {
    name.localizedCaseInsensitiveContains("imac") ? "desktopcomputer" : "laptopcomputer"
  }

  func sanitized() -> SystemMac? {
    guard let id = SystemText.identifier(id) else { return nil }
    let name = LinkRules.label(name, limit: Self.nameLimit)
    return SystemMac(id: id, name: name.isEmpty ? String(localized: "Mac") : name, lastSeenMs: lastSeenMs)
  }
}
