import Foundation
#if canImport(UIKit)
import QuartzCore
#endif

nonisolated public enum MediaClock {
  public static func now() -> Double {
    #if canImport(UIKit)
    CACurrentMediaTime()
    #else
    ProcessInfo.processInfo.systemUptime
    #endif
  }
}
