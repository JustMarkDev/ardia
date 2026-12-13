import Foundation

nonisolated public enum DownloadIndicatorState: Hashable, Sendable {
  case none
  case ring(progress: Double?)
  case warning(failures: Int)
  case done
}

nonisolated public struct RunningDownload: Hashable, Sendable {
  public var startedAt: TimeInterval
  public var received: Int64
  public var expected: Int64?

  public init(startedAt: TimeInterval, received: Int64, expected: Int64?) {
    self.startedAt = startedAt
    self.received = received
    self.expected = expected
  }
}

nonisolated public enum DownloadIndicatorRules {
  public static let ringDelay: TimeInterval = 0.8
  public static let doneHold: TimeInterval = 1.5

  public static func state(
    running: [RunningDownload], unseenFailures: Int, lastFinishedAt: TimeInterval?, now: TimeInterval
  ) -> DownloadIndicatorState {
    let shown = running.filter { now - $0.startedAt >= ringDelay }
    if !shown.isEmpty { return .ring(progress: progress(of: running)) }
    if unseenFailures > 0 { return .warning(failures: unseenFailures) }
    if let lastFinishedAt, now >= lastFinishedAt, now - lastFinishedAt < doneHold { return .done }
    return .none
  }

  public static func nextChange(
    running: [RunningDownload], lastFinishedAt: TimeInterval?, now: TimeInterval
  ) -> TimeInterval? {
    let pendingRing = running.map { $0.startedAt + ringDelay }.filter { $0 > now }.min()
    let doneEnds = lastFinishedAt.map { $0 + doneHold }.flatMap { $0 > now ? $0 : nil }
    return [pendingRing, doneEnds].compactMap(\.self).min()
  }

  public static func progress(of running: [RunningDownload]) -> Double? {
    guard !running.isEmpty else { return nil }
    var received: Int64 = 0
    var expected: Int64 = 0
    for download in running {
      guard let total = download.expected, total > 0 else { return nil }
      received += min(max(download.received, 0), total)
      expected += total
    }
    guard expected > 0 else { return nil }
    return min(max(Double(received) / Double(expected), 0), 1)
  }

  public static func value(for state: DownloadIndicatorState, running: Int) -> String {
    switch state {
    case .none:
      return ""
    case .ring(let progress):
      guard let progress else { return String(localized: "\(running) in progress") }
      let percent = Int((progress * 10).rounded(.down)) * 10
      return String(localized: "\(running) in progress, \(percent)%")
    case .warning(let failures):
      return failures == 1 ? String(localized: "1 failed") : String(localized: "\(failures) failed")
    case .done:
      return String(localized: "Finished")
    }
  }
}

nonisolated public enum DownloadFailureReason: String, Hashable, Sendable, CaseIterable {
  case network
  case noFile
  case insecureRedirect
  case tooManyRedirects
  case unsupported
  case cannotWrite
  case outOfSpace
  case cancelled

  public var detail: String {
    switch self {
    case .network: String(localized: "Check your connection and try again.")
    case .noFile: String(localized: "The site didn’t send the file.")
    case .insecureRedirect: String(localized: "The site moved it to an insecure address.")
    case .tooManyRedirects: String(localized: "The site kept redirecting.")
    case .unsupported: String(localized: "Ardia can’t save this kind of link.")
    case .cannotWrite: String(localized: "Ardia couldn’t write it to Downloads.")
    case .outOfSpace: String(localized: "Your phone is out of space.")
    case .cancelled: ""
    }
  }

  public static func from(domain: String, code: Int) -> DownloadFailureReason {
    if domain == NSURLErrorDomain {
      switch code {
      case NSURLErrorCancelled: return .cancelled
      case NSURLErrorHTTPTooManyRedirects: return .tooManyRedirects
      case NSURLErrorAppTransportSecurityRequiresSecureConnection: return .insecureRedirect
      case NSURLErrorUnsupportedURL: return .unsupported
      case NSURLErrorZeroByteResource, NSURLErrorBadServerResponse, NSURLErrorResourceUnavailable, NSURLErrorFileDoesNotExist:
        return .noFile
      case NSURLErrorCannotCreateFile, NSURLErrorCannotOpenFile, NSURLErrorCannotWriteToFile, NSURLErrorCannotMoveFile:
        return .cannotWrite
      default: return .network
      }
    }
    if domain == NSCocoaErrorDomain {
      return code == NSFileWriteOutOfSpaceError ? .outOfSpace : .cannotWrite
    }
    if domain == NSPOSIXErrorDomain, code == Int(ENOSPC) { return .outOfSpace }
    return .network
  }
}
