import Foundation
import Synchronization
import Testing
@testable import ArdiaRuntime

@Suite(.serialized) struct SyncFolderWatcherTests {
  nonisolated private final class Counter: Sendable {
    private let count = Mutex(0)
    func bump() { count.withLock { $0 += 1 } }
    var value: Int { count.withLock { $0 } }
  }

  private func externalWrite(_ data: Data, to file: URL) throws {
    var failure: NSError?
    var thrown: (any Error)?
    NSFileCoordinator(filePresenter: nil).coordinate(writingItemAt: file, options: .forReplacing, error: &failure) { url in
      do { try data.write(to: url, options: .atomic) } catch { thrown = error }
    }
    if let failure { throw failure }
    if let thrown { throw thrown }
  }

  private func settle(until done: () -> Bool) async {
    for _ in 0..<40 where !done() {
      try? await Task.sleep(for: .milliseconds(50))
    }
  }

  @Test("A file another process writes into the folder wakes the watcher")
  func externalWriteWakes() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let folder = CoordinatedSyncFolder(root: scratch.root, securityScoped: false)
    let changes = Counter()
    folder.watcher.start { changes.bump() }
    defer { folder.watcher.stop() }
    try externalWrite(Data("from the Mac".utf8), to: scratch.root.appending(path: "manifest.json"))
    await settle { changes.value > 0 }
    #expect(changes.value > 0)
  }

  @Test("The phone's own sync writes never wake its watcher")
  func ownWriteIsQuiet() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let folder = CoordinatedSyncFolder(root: scratch.root, securityScoped: false)
    let changes = Counter()
    folder.watcher.start { changes.bump() }
    defer { folder.watcher.stop() }
    try folder.write(path: "manifest.json", bytes: Data("from the phone".utf8))
    try folder.createDirectory(path: "chain")
    try folder.write(path: "chain/entry.nns", bytes: Data("entry".utf8))
    try folder.remove(path: "manifest.json")
    try? await Task.sleep(for: .seconds(1))
    #expect(changes.value == 0)
  }

  @Test("A directory keeps its own-write key after it appears")
  func directoryCreationPreservesKey() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let directory = scratch.root.appending(path: "chain")
    let before = SyncFolderWatcher.key(directory)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    #expect(SyncFolderWatcher.key(scratch.root.appending(path: "chain", directoryHint: .isDirectory)) == before)
  }

  @Test("An atomic write's temporary sibling counts as the file it replaces")
  func temporarySiblingMapsToItsFile() {
    let folder = URL(filePath: "/sync/chain", directoryHint: .isDirectory)
    #expect(SyncFolderWatcher.key(folder.appending(path: "manifest.json.sb-390cb452-zdrOF2")) == SyncFolderWatcher.key(folder.appending(path: "manifest.json")))
    #expect(SyncFolderWatcher.key(folder.appending(path: "other.json")) != SyncFolderWatcher.key(folder.appending(path: "manifest.json")))
  }

  @Test("A stopped watcher stays quiet")
  func stoppedIsQuiet() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let folder = CoordinatedSyncFolder(root: scratch.root, securityScoped: false)
    let changes = Counter()
    folder.watcher.start { changes.bump() }
    folder.watcher.stop()
    #expect(!folder.watcher.isWatching)
    try externalWrite(Data("late".utf8), to: scratch.root.appending(path: "manifest.json"))
    try? await Task.sleep(for: .milliseconds(500))
    #expect(changes.value == 0)
  }
}
