import ArdiaSystem
import Foundation
import Synchronization

final class RecordingOutbox: OutboxWriter, Sendable {
  private let state = Mutex<(requests: [OutboxRequest], failure: OutboxFailure?)>(([], nil))

  init(fails: Bool = false, failure: OutboxFailure = .refused) {
    state.withLock { $0.failure = fails ? failure : nil }
  }

  var requests: [OutboxRequest] { state.withLock { $0.requests } }

  func enqueue(_ request: OutboxRequest) throws(OutboxFailure) {
    let failure = state.withLock { state in
      if state.failure == nil { state.requests.append(request) }
      return state.failure
    }
    if let failure { throw failure }
  }
}

final class OpenedLinks: Sendable {
  private let state = Mutex<[URL]>([])

  var links: [URL] { state.withLock { $0 } }

  func add(_ url: URL) -> Bool {
    state.withLock { $0.append(url) }
    return true
  }
}

final class MemoryRecents: ShareRecentsStore, Sendable {
  private let state = Mutex(ShareRecents())

  init(_ recents: ShareRecents = ShareRecents()) {
    state.withLock { $0 = recents }
  }

  var saved: ShareRecents { state.withLock { $0 } }

  func load() -> ShareRecents { state.withLock { $0 } }
  func save(_ recents: ShareRecents) { state.withLock { $0 = recents } }
}

struct ScratchDirectory: ~Copyable {
  let url: URL

  init() throws {
    url = FileManager.default.temporaryDirectory.appending(path: "ardia-system-tests-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
  }

  deinit {
    try? FileManager.default.removeItem(at: url)
  }
}

enum Fixtures {
  static let mac = SystemMac(id: "mac-1", name: "MacBook Pro", lastSeenMs: 1_000_000)
  static let work = SystemSpace(id: "work", name: "Work", color: "blue", receivers: ["mac-1"])
  static let home = SystemSpace(id: "home", name: "Home", color: "green", isSelected: true, receivers: ["mac-1"])
  static let snapshot = SystemSnapshot(isSyncEnabled: true, macs: [mac], spaces: [work, home])
  static let page = SharedItem(content: .page(CheckedLink(url: "https://example.com/a", host: "example.com")), title: "Example")

  static func model(
    outbox: RecordingOutbox = RecordingOutbox(),
    recents: MemoryRecents = MemoryRecents(),
    opens: Bool = false,
    nowMs: Int64 = 1_000_000,
    signals: (() -> Void)? = nil
  ) -> ShareSheetModel {
    ShareSheetModel(
      outbox: outbox,
      recentsStore: recents,
      open: { _ in opens },
      finish: {},
      cancel: {},
      signal: signals ?? {},
      nowMs: { nowMs },
      dismissDelay: .seconds(3600)
    )
  }
}
