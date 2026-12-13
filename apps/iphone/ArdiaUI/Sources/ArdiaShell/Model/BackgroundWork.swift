import Foundation
#if canImport(UIKit)
import UIKit
#endif

public protocol BackgroundWork {
  func run(named name: String, _ work: @escaping () async -> Void)
}

public struct ImmediateBackgroundWork: BackgroundWork {
  public init() {}

  public func run(named name: String, _ work: @escaping () async -> Void) {
    Task { await work() }
  }
}

public protocol BackgroundTaskHost {
  associatedtype Token
  func begin(named name: String, expiration: @escaping () -> Void) -> Token?
  func end(_ token: Token)
}

public struct ExpiringBackgroundWork<Host: BackgroundTaskHost>: BackgroundWork {
  let host: Host

  public init(host: Host) {
    self.host = host
  }

  public func run(named name: String, _ work: @escaping () async -> Void) {
    let lease = BackgroundLease<Host>(host: host)
    let token = host.begin(named: name) { lease.expire() }
    if lease.expired {
      if let token { host.end(token) }
      return
    }
    lease.token = token
    lease.task = Task {
      await work()
      lease.finish()
    }
  }
}

final class BackgroundLease<Host: BackgroundTaskHost> {
  let host: Host
  var token: Host.Token?
  var task: Task<Void, Never>?
  private(set) var expired = false

  init(host: Host) {
    self.host = host
  }

  func expire() {
    expired = true
    task?.cancel()
    finish()
  }

  func finish() {
    guard let token else { return }
    self.token = nil
    host.end(token)
  }
}

#if canImport(UIKit)
public struct ApplicationBackgroundTasks: BackgroundTaskHost {
  public init() {}

  public func begin(named name: String, expiration: @escaping () -> Void) -> UIBackgroundTaskIdentifier? {
    let identifier = UIApplication.shared.beginBackgroundTask(withName: name) {
      MainActor.assumeIsolated { expiration() }
    }
    return identifier == .invalid ? nil : identifier
  }

  public func end(_ token: UIBackgroundTaskIdentifier) {
    UIApplication.shared.endBackgroundTask(token)
  }
}

public typealias SystemBackgroundWork = ExpiringBackgroundWork<ApplicationBackgroundTasks>

extension ExpiringBackgroundWork where Host == ApplicationBackgroundTasks {
  public init() {
    self.init(host: ApplicationBackgroundTasks())
  }
}
#endif
