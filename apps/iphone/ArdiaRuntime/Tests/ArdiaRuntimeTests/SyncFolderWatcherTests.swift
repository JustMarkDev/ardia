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

  @Test("Presenter callbacks through symlinks, ancestors and atomic siblings only suppress our own writes")
  func ownWriteAliases() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let root = scratch.root.appending(path: "private/var", directoryHint: .isDirectory)
    let alias = scratch.root.appending(path: "var", directoryHint: .isDirectory)
    let chain = root.appending(path: "chain", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: chain, withIntermediateDirectories: true)
    try FileManager.default.createSymbolicLink(at: alias, withDestinationURL: root)
    let watcher = SyncFolderWatcher(root: alias)
    let changes = Counter()
    watcher.start { changes.bump() }
    defer { watcher.stop() }
    watcher.noteOwnWrite(alias.appending(path: "chain/entry.nns"))
    watcher.presentedSubitemDidChange(at: root)
    watcher.presentedSubitemDidChange(at: chain)
    watcher.presentedSubitemDidChange(at: chain.appending(path: "entry.nns"))
    watcher.presentedSubitemDidAppear(at: chain.appending(path: "entry.nns.dat.nosync123"))
    watcher.presentedSubitemDidAppear(at: chain.appending(path: ".dat.nosync123"))
    #expect(changes.value == 0)
    watcher.presentedSubitemDidAppear(at: chain.appending(path: "peer.nns"))
    #expect(changes.value == 1)
  }

  @Test("An atomic write's temporary sibling counts as the file it replaces")
  func temporarySiblingMapsToItsFile() {
    let folder = URL(filePath: "/sync/chain", directoryHint: .isDirectory)
    #expect(SyncFolderWatcher.key(folder.appending(path: "manifest.json.sb-390cb452-zdrOF2")) == SyncFolderWatcher.key(folder.appending(path: "manifest.json")))
    #expect(SyncFolderWatcher.key(folder.appending(path: "other.json")) != SyncFolderWatcher.key(folder.appending(path: "manifest.json")))
  }

  @Test("Metadata-only presenter callbacks never wake the watcher and content changes still do")
  func metadataOnlyChangesAreQuiet() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let chain = scratch.root.appending(path: "chain", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: chain, withIntermediateDirectories: true)
    let file = chain.appending(path: "entry.nns")
    try Data("entry".utf8).write(to: file)
    let watcher = SyncFolderWatcher(root: scratch.root)
    let changes = Counter()
    watcher.start { changes.bump() }
    defer { watcher.stop() }
    watcher.presentedSubitemDidChange(at: file)
    watcher.presentedSubitemDidChange(at: chain)
    watcher.presentedItemDidChange()
    #expect(changes.value == 3)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path(percentEncoded: false))
    var excluded = URLResourceValues()
    excluded.isExcludedFromBackup = true
    var marked = file
    try marked.setResourceValues(excluded)
    for _ in 0..<3 {
      watcher.presentedSubitemDidChange(at: file)
      watcher.presentedSubitemDidChange(at: chain)
      watcher.presentedItemDidChange()
    }
    #expect(changes.value == 3)
    try Data("entry, rewritten".utf8).write(to: file)
    watcher.presentedSubitemDidChange(at: file)
    #expect(changes.value == 4)
    try FileManager.default.removeItem(at: file)
    watcher.presentedSubitemDidChange(at: file)
    #expect(changes.value == 5)
  }

  @Test("An iCloud item counts as changed when it becomes readable, as the folder listing sees it")
  func downloadReadinessMatchesTheListing() {
    #expect(SyncFolderWatcher.ContentIdentity.readable(nil))
    #expect(SyncFolderWatcher.ContentIdentity.readable(.current))
    #expect(SyncFolderWatcher.ContentIdentity.readable(.downloaded))
    #expect(!SyncFolderWatcher.ContentIdentity.readable(.notDownloaded))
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
