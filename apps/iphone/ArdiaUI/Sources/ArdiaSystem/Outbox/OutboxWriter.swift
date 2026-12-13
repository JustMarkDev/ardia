import Foundation

public nonisolated enum OutboxFailure: Error, Hashable, Sendable {
  case unavailable
  case refused
  case full
}

public nonisolated protocol OutboxWriter: Sendable {
  func enqueue(_ request: OutboxRequest) throws(OutboxFailure)
}
