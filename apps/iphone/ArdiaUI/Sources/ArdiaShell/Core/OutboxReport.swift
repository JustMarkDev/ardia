import Foundation

nonisolated public struct OutboxReport: Hashable, Sendable {
  public var applied: UInt32
  public var delivered: UInt32
  public var waiting: UInt32
  public var refused: UInt32
  public var setAside: UInt32
  public var expired: UInt32

  public init(applied: UInt32 = 0, delivered: UInt32 = 0, waiting: UInt32 = 0, refused: UInt32 = 0, setAside: UInt32 = 0, expired: UInt32 = 0) {
    self.applied = applied
    self.delivered = delivered
    self.waiting = waiting
    self.refused = refused
    self.setAside = setAside
    self.expired = expired
  }

  public var needsSyncCycle: Bool { delivered > 0 }
}

extension CoreServices {
  public func ingestOutboxReport() async throws(CoreError) -> OutboxReport {
    OutboxReport(applied: try await ingestOutbox())
  }

  public func runSyncCycle() async {}
}
