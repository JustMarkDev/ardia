import Foundation

public nonisolated struct ShareRecents: Codable, Hashable, Sendable {
  public static let limit = 32
  public static let encodedLimit = 16 * 1024
  public static let repeatWindowMs: Int64 = 10_000

  public struct Use: Codable, Hashable, Sendable {
    public var spaceId: String
    public var macId: String
    public var atMs: Int64
  }

  public struct LastSend: Codable, Hashable, Sendable {
    public var key: String
    public var atMs: Int64

    public init(key: String, atMs: Int64) {
      self.key = key
      self.atMs = atMs
    }
  }

  public var uses: [Use]
  public var lastSend: LastSend?
  public var macId: String?

  public init(uses: [Use] = [], lastSend: LastSend? = nil, macId: String? = nil) {
    self.uses = uses
    self.lastSend = lastSend
    self.macId = macId
  }

  public static func key(url: String, macId: String, spaceId: String?) -> String {
    [macId, spaceId ?? "", url].joined(separator: "\n")
  }

  public func isRepeat(_ key: String, nowMs: Int64) -> Bool {
    guard let lastSend, lastSend.key == key else { return false }
    let elapsed = nowMs - lastSend.atMs
    return elapsed >= 0 && elapsed < Self.repeatWindowMs
  }

  public func noting(spaceId: String?, macId: String, key: String, atMs: Int64) -> ShareRecents {
    var next = self
    if let spaceId {
      next.uses.removeAll { $0.spaceId == spaceId && $0.macId == macId }
      next.uses.insert(Use(spaceId: spaceId, macId: macId, atMs: atMs), at: 0)
      next.uses = Array(next.uses.prefix(Self.limit))
    }
    next.lastSend = LastSend(key: key, atMs: atMs)
    next.macId = macId
    return next
  }

  public func rank(of spaceId: String, on macId: String) -> Int? {
    uses.filter { $0.macId == macId }.firstIndex { $0.spaceId == spaceId }
  }
}
