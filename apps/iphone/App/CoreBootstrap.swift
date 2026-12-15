import ArdiaDesign
import ArdiaRuntime
import ArdiaShell
import Foundation
import os

enum CoreBootstrap {
  static let log = Logger(subsystem: AppIdentity.current.bundleRoot, category: "launch")

  static func runtime(tracing: Bool) -> (CoreRuntime, CorePaths)? {
    guard let paths = try? CorePaths.standard() else {
      log.fault("core.paths unavailable")
      return nil
    }
    CoreLogBridge.install()
    let runtime = CoreRuntime()
    let log = Self.log
    Task.detached(priority: .userInitiated) {
      let report = await runtime.open(paths: paths)
      LaunchTrace.mark("core-open", printing: tracing)
      switch report.phase {
      case .open:
        log.info("core.open \(Int(report.openDuration / .milliseconds(1)), privacy: .public)ms")
      case .failed, .opening, .closed:
        log.error("core.open failed")
      }
    }
    return (runtime, paths)
  }
}
