import Foundation

nonisolated public struct DownloadActivityPacing: Hashable, Sendable {
  public static let interval: TimeInterval = 1
  public static let refresh: TimeInterval = 15
  public static let staleAfter: TimeInterval = 30
  public static let step = 0.05
  public static let minimumBytes: Int64 = 1_000_000

  private var lastAt: TimeInterval?
  private var lastFraction: Double?

  public init() {}

  public static func wanted(expected: Int64?, received: Int64) -> Bool {
    guard let expected else { return received >= minimumBytes }
    return expected >= minimumBytes
  }

  public mutating func shouldUpdate(received: Int64, expected: Int64?, at time: TimeInterval) -> Bool {
    let fraction = expected.flatMap { $0 > 0 ? min(max(Double(received) / Double($0), 0), 1) : nil }
    if let lastAt {
      guard time - lastAt >= Self.interval else { return false }
      if let fraction, let lastFraction, fraction < 1, abs(fraction - lastFraction) < Self.step, time - lastAt < Self.refresh { return false }
    }
    lastAt = time
    lastFraction = fraction
    return true
  }
}
