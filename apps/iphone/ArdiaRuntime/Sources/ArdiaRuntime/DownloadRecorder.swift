import ArdiaCoreKit
import ArdiaWeb
import Foundation

public final class DownloadRecorder: DownloadObserving {
  public static let progressInterval: TimeInterval = 2

  private let runtime: CoreRuntime
  private let forward: (any DownloadObserving)?
  private let uptime: () -> TimeInterval
  private let wallClock: () -> Date
  private var lastWrite: [UUID: TimeInterval] = [:]
  private var settled: Set<UUID> = []
  private let writes: AsyncStream<DownloadRecord>.Continuation

  public convenience init(
    runtime: CoreRuntime, forwardingTo forward: (any DownloadObserving)?, uptime: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wallClock: @escaping () -> Date = { .now }
  ) {
    self.init(
      runtime: runtime, forwardingTo: forward, uptime: uptime, wallClock: wallClock,
      write: { record in _ = try? await runtime.openedClient()?.downloads.put(record: record) })
  }

  init(
    runtime: CoreRuntime, forwardingTo forward: (any DownloadObserving)?, uptime: @escaping () -> TimeInterval, wallClock: @escaping () -> Date,
    write: @escaping @Sendable (DownloadRecord) async -> Void
  ) {
    self.runtime = runtime
    self.forward = forward
    self.uptime = uptime
    self.wallClock = wallClock
    let (stream, continuation) = AsyncStream.makeStream(of: DownloadRecord.self, bufferingPolicy: .unbounded)
    writes = continuation
    Task {
      for await record in stream {
        await write(record)
      }
    }
  }

  deinit {
    writes.finish()
  }

  public func downloadChanged(_ item: DownloadCenter.Item) {
    forward?.downloadChanged(item)
    guard let record = record(for: item) else { return }
    writes.yield(record)
  }

  func record(for item: DownloadCenter.Item) -> DownloadRecord? {
    record(
      id: item.id, name: item.name, isPrivate: item.isPrivate, startedAt: item.startedAt, received: item.received, expected: item.expected,
      phase: item.phase, site: item.site)
  }

  func record(
    id: UUID, name: String, isPrivate: Bool, startedAt: TimeInterval, received: Int64, expected: Int64?, phase: DownloadCenter.Item.Phase,
    site: String?
  ) -> DownloadRecord? {
    guard !isPrivate, !settled.contains(id) else { return nil }
    let now = uptime()
    if phase == .running {
      if let last = lastWrite[id], now - last < Self.progressInterval { return nil }
      lastWrite[id] = now
    } else {
      lastWrite[id] = nil
      settled.insert(id)
    }
    let started = wallClock().addingTimeInterval(startedAt - now)
    let state: DownloadState
    var failure: String?
    var finished: Int64?
    switch phase {
    case .running:
      state = .running
    case .finished:
      state = .finished
      finished = wallClock().unixMilliseconds
    case .failed(let reason):
      state = reason == .cancelled ? .cancelled : .failed
      failure = reason == .cancelled ? nil : reason.detail
      finished = wallClock().unixMilliseconds
    }
    let source = site.flatMap { site -> String? in
      let lower = site.lowercased()
      return (lower.hasPrefix("https://") || lower.hasPrefix("http://")) && site.utf8.count <= 8192 ? site : nil
    }
    return DownloadRecord(
      id: id.uuidString.lowercased(),
      sourceUrl: source ?? "",
      fileName: cleanFileName(name: name),
      mimeType: nil,
      expectedBytes: expected,
      receivedBytes: received,
      state: state,
      failure: failure,
      startedMs: started.unixMilliseconds,
      finishedMs: finished
    )
  }
}
