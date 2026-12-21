#if canImport(UIKit)
import ArdiaDesign
import Foundation
import Testing
import UIKit
@testable import ArdiaWeb

@Suite struct TabSnapshotPrivacyTests {
  func image(width: CGFloat = 4, height: CGFloat = 4) -> UIImage {
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    return UIGraphicsImageRenderer(size: CGSize(width: width, height: height), format: format).image { context in
      UIColor.red.setFill()
      context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    }
  }

  func waitForFile(_ name: String, in directory: URL) async throws {
    for _ in 0..<200 where !FileManager.default.fileExists(atPath: directory.appending(path: name).path(percentEncoded: false)) {
      try await Task.sleep(for: .milliseconds(10))
    }
  }

  @Test func `an Incognito snapshot never reaches the disk`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: "snapshots-\(UUID().uuidString)", directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = TabSnapshotStore(directory: directory)
    store.store(image(), for: "private-tab", isPrivate: true)
    store.store(image(), for: "normal-tab", isPrivate: false)
    #expect(store.image(for: "private-tab") != nil)
    for _ in 0..<200 where !FileManager.default.fileExists(atPath: directory.appending(path: "normal-tab.jpg").path(percentEncoded: false)) {
      try await Task.sleep(for: .milliseconds(10))
    }
    let files = (try? FileManager.default.contentsOfDirectory(atPath: directory.path(percentEncoded: false))) ?? []
    #expect(files == ["normal-tab.jpg"])
    let located = try #require(TabSnapshotStore.file(for: "normal-tab", in: store.directory))
    #expect(FileManager.default.fileExists(atPath: located.path(percentEncoded: false)))
    #expect(TabSnapshotStore.file(for: "private-tab", in: store.directory).map { FileManager.default.fileExists(atPath: $0.path(percentEncoded: false)) } == false)
    store.forgetPrivate()
    #expect(store.image(for: "private-tab") == nil)
  }

  @Test func `pruning and a relaunch never bring an Incognito snapshot back`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: "snapshots-\(UUID().uuidString)", directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = TabSnapshotStore(directory: directory)
    store.store(image(), for: "private-tab", isPrivate: true)
    store.store(image(), for: "closed-tab", isPrivate: false)
    try await waitForFile("closed-tab.jpg", in: directory)
    await TabSnapshotStore.prune(directory, keeping: ["private-tab.jpg"], limit: TabSnapshotStore.diskLimit)
    #expect(((try? FileManager.default.contentsOfDirectory(atPath: directory.path(percentEncoded: false))) ?? []).isEmpty)
    let relaunched = TabSnapshotStore(directory: directory)
    #expect(relaunched.snapshot(for: "private-tab") == nil)
    try await Task.sleep(for: .milliseconds(100))
    #expect(relaunched.image(for: "private-tab") == nil)
  }

  @Test func `a snapshot on disk shows a placeholder first, then arrives off the main thread with a revision bump`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: "snapshots-\(UUID().uuidString)", directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }
    TabSnapshotStore(directory: directory).store(image(width: 40, height: 80), for: "kept", isPrivate: false)
    try await waitForFile("kept.jpg", in: directory)
    let store = TabSnapshotStore(directory: directory)
    let before = store.revision
    #expect(store.snapshot(for: "kept") == nil)
    for _ in 0..<200 where store.image(for: "kept") == nil {
      try await Task.sleep(for: .milliseconds(10))
    }
    #expect(store.snapshot(for: "kept") != nil)
    #expect(store.revision > before)
    #expect(store.snapshot(for: "never-saved") == nil)
  }

  @Test func `a page opened from its card shows the card's thumbnail until the full snapshot loads`() throws {
    let store = TabSnapshotStore(directory: nil)
    let card = try #require(image(width: 20, height: 40).cgImage)
    store.thumbnails.provide(card, for: "opened")
    #expect(store.image(for: "opened") == nil)
    #expect(store.snapshot(for: "opened") != nil)
    #expect(store.snapshot(for: "unknown") == nil)

    store.store(image(), for: "private-tab", isPrivate: true)
    store.thumbnails.provide(card, for: "private-tab")
    store.forgetPrivate()
    #expect(store.snapshot(for: "private-tab") == nil)
  }

  @Test func `memory holds snapshots up to a byte budget and lets the least recently shown go`() throws {
    let page = image(width: 100, height: 200)
    let cost = TabSnapshotStore.cost(of: page)
    let store = TabSnapshotStore(directory: nil, memoryCostLimit: cost * 2)
    store.store(page, for: "a", isPrivate: true)
    store.store(page, for: "b", isPrivate: true)
    #expect(store.snapshot(for: "a") != nil)
    store.store(page, for: "c", isPrivate: true)
    #expect(store.image(for: "b") == nil)
    #expect(store.image(for: "a") != nil)
    #expect(store.image(for: "c") != nil)
    #expect(store.memoryCost == cost * 2)
  }
}
#endif
