import Foundation

nonisolated public struct DownloadProgressThrottle: Hashable, Sendable {
  public static let interval: TimeInterval = 0.1
  public static let step = 0.01

  private var lastAt: TimeInterval?
  private var lastReceived: Int64 = 0
  private var lastExpected: Int64?

  public init() {}

  public mutating func admits(received: Int64, expected: Int64?, at time: TimeInterval) -> Bool {
    guard shouldForward(received: received, expected: expected, at: time) else { return false }
    lastAt = time
    lastReceived = received
    lastExpected = expected
    return true
  }

  private func shouldForward(received: Int64, expected: Int64?, at time: TimeInterval) -> Bool {
    guard let lastAt else { return true }
    if received == lastReceived, expected == lastExpected { return false }
    if expected != lastExpected { return true }
    if let expected, expected > 0, received >= expected { return true }
    if time - lastAt >= Self.interval { return true }
    guard let expected, expected > 0 else { return false }
    return Double(received - lastReceived) / Double(expected) >= Self.step
  }
}
