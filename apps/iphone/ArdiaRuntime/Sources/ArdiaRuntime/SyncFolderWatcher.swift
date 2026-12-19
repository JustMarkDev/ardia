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
    guard let root = presentedItemURL else { return }
    let rootKey = Self.key(root)
    var path = Self.key(url)
    let now = clock.now
    state.withLock { state in
      state.ownWrites = state.ownWrites.filter { now - $0.value < Self.ownWriteEcho }
      state.ownWrites[path] = now
      while path.hasPrefix(rootKey + "/") {
        path = (path as NSString).deletingLastPathComponent
        state.ownWrites[path] = now
      }
      state.lastOwnWrite = now
    }
  }

  static func key(_ url: URL) -> String {
    let name = url.lastPathComponent
    let suffix = name.range(of: ".sb-") ?? name.range(of: ".dat.nosync")
    let file = suffix.map { String(name[..<$0.lowerBound]) } ?? name
    let parent = url.deletingLastPathComponent().resolvingSymlinksInPath()
    let target = file.isEmpty ? parent : parent.appending(path: file)
    return target.resolvingSymlinksInPath().standardizedFileURL.path
  }

  private func changed(_ url: URL?) {
    let key = url.map(Self.key)
    let now = clock.now
    let callback = state.withLock { state -> (@Sendable () -> Void)? in
      guard state.watching else { return nil }
      if let key {
        if let written = state.ownWrites[key], now - written < Self.ownWriteEcho { return nil }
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
