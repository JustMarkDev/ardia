import ArdiaCoreKit
import ArdiaSystem
import Foundation

nonisolated struct CoreOutboxWriter: OutboxWriter {
  let directory: URL?

  init(directory: URL? = AppGroup.systemDirectory) {
    self.directory = directory
  }

  func enqueue(_ request: OutboxRequest) throws(OutboxFailure) {
    guard let directory else { throw .unavailable }
    do {
      _ = try outboxEnqueue(appGroupDir: directory.path(percentEncoded: false), action: Self.action(request), nowMs: Date().unixMilliseconds)
    } catch CoreError.OutboxFull {
      throw .full
    } catch {
      throw .refused
    }
  }

  static func action(_ request: OutboxRequest) -> OutboxAction {
    switch request {
    case .open(let url): .open(url: url)
    case .addTab(let url, let title, let spaceId): .addTab(url: url, title: title, spaceId: spaceId)
    case .sendToMac(let url, let title, let deviceId, let spaceId): .sendToMac(url: url, title: title, deviceId: deviceId, spaceId: spaceId)
    }
  }
}
