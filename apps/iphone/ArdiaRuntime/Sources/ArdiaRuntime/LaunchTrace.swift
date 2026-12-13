import ArdiaDesign
import Darwin
import Foundation
import os

nonisolated public enum LaunchTrace {
  static let signposter = OSSignposter(subsystem: AppIdentity.current.bundleRoot, category: "launch")

  public static let processStart: Date? = {
    var info = kinfo_proc()
    var size = MemoryLayout<kinfo_proc>.stride
    var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&name, 4, &info, &size, nil, 0) == 0 else { return nil }
    let start = info.kp_proc.p_un.__p_starttime
    return Date(timeIntervalSince1970: TimeInterval(start.tv_sec) + TimeInterval(start.tv_usec) / 1_000_000)
  }()

  public static func millisecondsSinceStart(now: Date = .now) -> Int {
    guard let processStart else { return -1 }
    return Int((now.timeIntervalSince(processStart) * 1000).rounded())
  }

  public static func mark(_ name: StaticString, printing: Bool) {
    signposter.emitEvent(name)
    guard printing else { return }
    print("ardia.launch \(name) \(millisecondsSinceStart())ms")
  }
}
