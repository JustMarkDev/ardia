import Foundation
import Observation

nonisolated public struct BrowseForMeRequest: Hashable, Sendable, Identifiable {
  public enum Kind: Hashable, Sendable {
    case browse(query: String, isPrivate: Bool)
    case settings
  }

  public let id: UUID
  public let kind: Kind

  public init(id: UUID = UUID(), kind: Kind) {
    self.id = id
    self.kind = kind
  }
}

@Observable
public final class BrowseForMeRequests {
  public static let shared = BrowseForMeRequests()
  public static let longestQuery = 500

  public private(set) var latest: BrowseForMeRequest?

  public init() {}

  @discardableResult
  public func browse(_ query: String, isPrivate: Bool) -> Bool {
    let trimmed = String(query.trimmingCharacters(in: .whitespacesAndNewlines).prefix(Self.longestQuery))
    guard !trimmed.isEmpty else { return false }
    latest = BrowseForMeRequest(kind: .browse(query: trimmed, isPrivate: isPrivate))
    return true
  }

  public func openSettings() {
    latest = BrowseForMeRequest(kind: .settings)
  }

  public func finish(_ request: BrowseForMeRequest) {
    guard latest?.id == request.id else { return }
    latest = nil
  }
}
