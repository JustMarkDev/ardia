public import ArdiaMobile
import os

public final class SystemCoreLogger: CoreLogger {
    private let logger: Logger

    public init(subsystem: String, category: String = "core") {
        logger = Logger(subsystem: subsystem, category: category)
    }

    public func log(level: LogLevel, code: String, count: Int64?) {
        let count = count.map(String.init) ?? "-"
        switch level {
        case .error:
            logger.error("\(code, privacy: .public) \(count, privacy: .public)")
        case .warn:
            logger.warning("\(code, privacy: .public) \(count, privacy: .public)")
        case .info:
            logger.info("\(code, privacy: .public) \(count, privacy: .public)")
        case .debug:
            logger.debug("\(code, privacy: .public) \(count, privacy: .public)")
        }
    }

    public static func install(subsystem: String, level: LogLevel) {
        setLogger(logger: SystemCoreLogger(subsystem: subsystem), level: level)
    }
}
