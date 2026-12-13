#if canImport(WebKit)
import ArdiaSystem
import Foundation
import Observation
import Synchronization
import WebKit

@Observable
public final class DownloadCenter: NSObject {
  public struct Item: Identifiable, Hashable {
    public enum Phase: Hashable {
      case running
      case finished(URL)
      case failed(DownloadFailureReason)
    }

    public let id: UUID
    public var name: String
    public var isPrivate: Bool
    public var startedAt: TimeInterval
    public var received: Int64 = 0
    public var expected: Int64?
    public var phase: Phase = .running
    public var site: String?
  }

  public private(set) var items: [Item] = []
  public private(set) var unseenFailures = 0
  public private(set) var lastFinishedAt: TimeInterval?
  @ObservationIgnored public var onFailure: ((String, DownloadFailureReason) -> Void)?
  @ObservationIgnored public var observer: (any DownloadObserving)?
  @ObservationIgnored private var downloads: [ObjectIdentifier: (id: UUID, download: WKDownload)] = [:]
  @ObservationIgnored private var progressWatches: [UUID: [NSKeyValueObservation]] = [:]
  @ObservationIgnored private let directory: URL?
  @ObservationIgnored private let now: () -> TimeInterval

  public static let keptFailures = 20

  public init(directory: URL? = DownloadCenter.standardDirectory(), now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
    self.directory = directory
    self.now = now
  }

  public nonisolated static func standardDirectory() -> URL? {
    FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first?.appending(path: "Downloads", directoryHint: .isDirectory)
  }

  public var running: [RunningDownload] {
    items.compactMap { item in
      guard item.phase == .running else { return nil }
      return RunningDownload(startedAt: item.startedAt, received: item.received, expected: item.expected)
    }
  }

  public func indicator(at time: TimeInterval? = nil) -> DownloadIndicatorState {
    DownloadIndicatorRules.state(running: running, unseenFailures: unseenFailures, lastFinishedAt: lastFinishedAt, now: time ?? now())
  }

  public func nextIndicatorChange(at time: TimeInterval? = nil) -> TimeInterval? {
    DownloadIndicatorRules.nextChange(running: running, lastFinishedAt: lastFinishedAt, now: time ?? now())
  }

  public func markFailuresSeen() {
    unseenFailures = 0
  }

  public func track(_ download: WKDownload, isPrivate: Bool, site: String? = nil) {
    let id = UUID()
    download.delegate = self
    downloads[ObjectIdentifier(download)] = (id, download)
    items.append(Item(id: id, name: DownloadName.fallback, isPrivate: isPrivate, startedAt: now(), site: site))
    let progress = download.progress
    let throttle = Mutex(DownloadProgressThrottle())
    progressWatches[id] = [
      progress.observe(\.completedUnitCount, options: [.new]) { [weak self] observed, _ in
        let received = observed.completedUnitCount
        let expected = observed.totalUnitCount > 0 ? observed.totalUnitCount : nil
        let uptime = ProcessInfo.processInfo.systemUptime
        guard throttle.withLock({ $0.admits(received: received, expected: expected, at: uptime) }) else { return }
        Task { @MainActor in self?.update(id, received: received, expected: expected) }
      }
    ]
  }

  public func acceptCancels(from links: SystemLinkCenter) {
    links.installDownloadCanceler { [weak self] id in self?.cancel(id) }
  }

  public func cancel(activityID: String) {
    guard let id = UUID(uuidString: activityID) else { return }
    cancel(id)
  }

  public func cancel(_ id: UUID) {
    guard let entry = downloads.values.first(where: { $0.id == id }) else { return }
    entry.download.cancel { _ in }
    finish(id, phase: .failed(.cancelled))
  }

  public func forgetPrivate() {
    for entry in downloads.values where items.first(where: { $0.id == entry.id })?.isPrivate == true {
      entry.download.cancel { _ in }
    }
    items.removeAll { $0.isPrivate && $0.phase == .running }
  }

  private func update(_ id: UUID, received: Int64, expected: Int64?) {
    guard let index = items.firstIndex(where: { $0.id == id }), items[index].phase == .running else { return }
    items[index].received = max(received, 0)
    items[index].expected = expected
    observer?.downloadChanged(items[index])
  }

  private func item(for download: WKDownload) -> UUID? {
    downloads[ObjectIdentifier(download)]?.id
  }

  private func finish(_ id: UUID, phase: Item.Phase) {
    progressWatches[id]?.forEach { $0.invalidate() }
    progressWatches[id] = nil
    downloads = downloads.filter { $0.value.id != id }
    guard let index = items.firstIndex(where: { $0.id == id }), items[index].phase == .running else { return }
    items[index].phase = phase
    observer?.downloadChanged(items[index])
    switch phase {
    case .finished:
      lastFinishedAt = now()
    case .failed(let reason) where reason != .cancelled:
      unseenFailures += 1
      onFailure?(items[index].name, reason)
    default:
      break
    }
    let failures = items.indices.filter { if case .failed = items[$0].phase { true } else { false } }
    if failures.count > Self.keptFailures {
      let drop = Set(failures.prefix(failures.count - Self.keptFailures).map { items[$0].id })
      items.removeAll { drop.contains($0.id) }
    }
  }

  func destination(for name: String) -> URL? {
    guard let directory else { return nil }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    } catch {
      return nil
    }
    let unique = DownloadName.unique(name) { candidate in
      FileManager.default.fileExists(atPath: directory.appending(path: candidate).path(percentEncoded: false))
    }
    return directory.appending(path: unique)
  }
}

@MainActor public protocol DownloadObserving: AnyObject {
  func downloadChanged(_ item: DownloadCenter.Item)
}

extension DownloadCenter: WKDownloadDelegate {
  public func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? {
    guard let id = item(for: download) else { return nil }
    let name = DownloadName.shown(suggested: suggestedFilename, url: response.url)
    if let index = items.firstIndex(where: { $0.id == id }) {
      items[index].name = name
      if response.expectedContentLength > 0 { items[index].expected = response.expectedContentLength }
    }
    guard let url = destination(for: name) else {
      finish(id, phase: .failed(.cannotWrite))
      return nil
    }
    if let index = items.firstIndex(where: { $0.id == id }) {
      items[index].name = url.lastPathComponent
      observer?.downloadChanged(items[index])
    }
    return url
  }

  public func download(
    _ download: WKDownload, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest
  ) async -> WKDownload.RedirectPolicy {
    let wasSecure = response.url?.scheme?.lowercased() == "https"
    let staysSecure = request.url?.scheme?.lowercased() == "https"
    guard !wasSecure || staysSecure else {
      if let id = item(for: download) { finish(id, phase: .failed(.insecureRedirect)) }
      return .cancel
    }
    return .allow
  }

  public func downloadDidFinish(_ download: WKDownload) {
    guard let id = item(for: download), let directory else { return }
    let final = download.progress
    if let index = items.firstIndex(where: { $0.id == id }), final.completedUnitCount > items[index].received {
      items[index].received = final.completedUnitCount
    }
    guard let item = items.first(where: { $0.id == id }) else { return }
    let file = directory.appending(path: item.name)
    try? FileManager.default.setAttributes([.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: file.path(percentEncoded: false))
    finish(id, phase: .finished(file))
  }

  public func download(_ download: WKDownload, didFailWithError error: any Error, resumeData: Data?) {
    guard let id = item(for: download) else { return }
    let error = error as NSError
    finish(id, phase: .failed(DownloadFailureReason.from(domain: error.domain, code: error.code)))
  }
}
#endif
