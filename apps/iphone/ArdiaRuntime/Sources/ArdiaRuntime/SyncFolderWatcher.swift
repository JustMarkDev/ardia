import Foundation
import Synchronization

nonisolated public final class SyncFolderWatcher: NSObject, NSFilePresenter, Sendable {
  public static let ownWriteEcho = Duration.seconds(5)

  public let presentedItemURL: URL?
  public let presentedItemOperationQueue: OperationQueue
  private let state = Mutex<State>(State())
  private let clock = ContinuousClock()

  private struct State {
    var watching = false
    var onChange: (@Sendable () -> Void)?
    var ownWrites: [String: ContinuousClock.Instant] = [:]
    var lastOwnWrite: ContinuousClock.Instant?
  }

  init(root: URL) {
    presentedItemURL = root
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    queue.qualityOfService = .utility
    presentedItemOperationQueue = queue
  }

  public var isWatching: Bool { state.withLock(\.watching) }

  public func start(onChange: @escaping @Sendable () -> Void) {
    let added = state.withLock { state in
      state.onChange = onChange
      defer { state.watching = true }
      return !state.watching
    }
    if added { NSFileCoordinator.addFilePresenter(self) }
  }

  public func stop() {
    let removed = state.withLock { state in
      state.onChange = nil
      defer { state.watching = false }
      return state.watching
    }
    if removed { NSFileCoordinator.removeFilePresenter(self) }
  }

  func noteOwnWrite(_ url: URL) {
    let now = clock.now
    state.withLock { state in
      state.ownWrites = state.ownWrites.filter { now - $0.value < Self.ownWriteEcho }
      state.ownWrites[Self.key(url)] = now
      state.lastOwnWrite = now
    }
  }

  static func key(_ url: URL) -> String {
    let name = url.lastPathComponent
    let file = name.range(of: ".sb-").map { String(name[..<$0.lowerBound]) } ?? name
    return url.deletingLastPathComponent().appending(path: file).standardizedFileURL.path(percentEncoded: false)
  }

  private func changed(_ url: URL?) {
    let now = clock.now
    let callback = state.withLock { state -> (@Sendable () -> Void)? in
      guard state.watching else { return nil }
      if let url {
        if let written = state.ownWrites[Self.key(url)], now - written < Self.ownWriteEcho { return nil }
      } else if let last = state.lastOwnWrite, now - last < Self.ownWriteEcho {
        return nil
      }
      return state.onChange
    }
    callback?()
  }

  public func presentedItemDidChange() { changed(nil) }
  public func presentedSubitemDidAppear(at url: URL) { changed(url) }
  public func presentedSubitemDidChange(at url: URL) { changed(url) }
  public func presentedSubitem(at oldURL: URL, didMoveTo newURL: URL) { changed(newURL) }
  public func accommodatePresentedSubitemDeletion(at url: URL, completionHandler: @escaping @Sendable ((any Error)?) -> Void) {
    completionHandler(nil)
    changed(url)
  }
}
