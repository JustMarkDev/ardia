import ArdiaCoreKit
import ArdiaDesign
import Foundation
import os

nonisolated public final class CoreLogBridge: CoreLogger {
  private let logger: Logger

  public init(subsystem: String = AppIdentity.current.bundleRoot, category: String = "core") {
    logger = Logger(subsystem: subsystem, category: category)
  }

  public static func isPlainCode(_ code: String) -> Bool {
    !code.isEmpty && code.utf8.count <= 64
      && code.unicodeScalars.allSatisfy { ("a"..."z").contains($0) || ("0"..."9").contains($0) || "._-".unicodeScalars.contains($0) }
  }

  public func log(level: LogLevel, code: String, count: Int64?) {
    let count = count ?? -1
    if Self.isPlainCode(code) {
      switch level {
      case .error: logger.error("\(code, privacy: .public) \(count, privacy: .public)")
      case .warn: logger.warning("\(code, privacy: .public) \(count, privacy: .public)")
      case .info: logger.info("\(code, privacy: .public) \(count, privacy: .public)")
      case .debug: logger.debug("\(code, privacy: .public) \(count, privacy: .public)")
      }
    } else {
      switch level {
      case .error: logger.error("\(code, privacy: .private(mask: .hash)) \(count, privacy: .public)")
      case .warn: logger.warning("\(code, privacy: .private(mask: .hash)) \(count, privacy: .public)")
      case .info, .debug: logger.info("\(code, privacy: .private(mask: .hash)) \(count, privacy: .public)")
      }
    }
  }

  public static func install(level: LogLevel = .info) {
    setLogger(logger: CoreLogBridge(), level: level)
  }
}
