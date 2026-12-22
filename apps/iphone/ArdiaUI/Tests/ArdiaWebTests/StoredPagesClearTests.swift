import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct StoredPagesClearTests {
  private func scratch() -> URL {
    FileManager.default.temporaryDirectory.appending(path: "stored-pages-\(UUID().uuidString)", directoryHint: .isDirectory)
  }

  private func allow(_ mode: Int, _ folder: URL) throws {
    try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: folder.path(percentEncoded: false))
  }

  @Test func `a folder that can't be read is never taken for an empty one`() async throws {
    let folder = scratch()
    let store = SessionStateStore(directory: folder)
    store.save(Data("page".utf8), for: "tab")
    await store.flushed()
    try allow(0o000, folder)
    defer {
      try? allow(0o700, folder)
      try? FileManager.default.removeItem(at: folder)
    }
    #expect(await store.removeAll() == false)
    #expect(TabFileName.noneLeft(extension: "jpg", in: folder) == false)
    try allow(0o700, folder)
    #expect(await store.removeAll())
    #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path(percentEncoded: false)).isEmpty)
  }

  @Test func `a folder that was never made has nothing left in it`() async {
    #expect(await SessionStateStore(directory: scratch()).removeAll())
    #expect(await SessionStateStore(directory: nil).removeAll())
  }
}
