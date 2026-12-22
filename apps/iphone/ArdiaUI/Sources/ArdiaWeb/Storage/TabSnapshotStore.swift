#if canImport(UIKit)
import ArdiaDesign
import Observation
import SwiftUI
import UIKit

@Observable
public final class TabSnapshotStore: TabSnapshotProviding {
  public nonisolated static let pixelWidth = 800
  public nonisolated static let longestFile = 3 * 1024 * 1024
  public nonisolated static let memoryCostLimit = 48 * 1024 * 1024
  public nonisolated static let diskLimit = 64 * 1024 * 1024

  public private(set) var revision = 0
  @ObservationIgnored private var memory: CostCache<UIImage>
  @ObservationIgnored private var slots: [String: SnapshotSlot] = [:]
  @ObservationIgnored private var privateIDs: Set<String> = []
  @ObservationIgnored private var loading: Set<String> = []
  @ObservationIgnored private var missing: Set<String> = []
  @ObservationIgnored private var writes: [UUID: Task<Void, Never>] = [:]
  @ObservationIgnored public nonisolated let directory: URL?
  @ObservationIgnored public nonisolated let thumbnails: TabThumbnails

  public init(directory: URL? = TabSnapshotStore.standardDirectory(), memoryCostLimit: Int = TabSnapshotStore.memoryCostLimit) {
    self.directory = directory
    memory = CostCache(limit: memoryCostLimit)
    thumbnails = TabThumbnails(costLimit: memoryCostLimit) { id in TabSnapshotStore.file(for: id, in: directory) }
  }

  public nonisolated static func standardDirectory() -> URL? {
    FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.appending(path: "TabSnapshots", directoryHint: .isDirectory)
  }

  public var memoryCost: Int { memory.totalCost }

  public func snapshot(for tabID: String) -> Image? {
    let slot = slot(for: tabID)
    if memory.value(for: tabID) == nil { load(tabID) }
    if let image = slot.image { return image }
    guard !privateIDs.contains(tabID), let card = thumbnails.latest(tabID) else { return nil }
    return Image(decorative: card, scale: 1)
  }

  public func image(for tabID: String) -> UIImage? {
    memory.value(for: tabID)
  }

  public func prefetch(_ tabIDs: [String]) {
    for id in tabIDs where memory.peek(id) == nil { load(id) }
  }

  public func store(_ image: UIImage, for tabID: String, isPrivate: Bool) {
    missing.remove(tabID)
    loading.remove(tabID)
    remember(image, for: tabID)
    if isPrivate {
      privateIDs.insert(tabID)
      thumbnails.provide(nil, for: tabID)
    } else {
      privateIDs.remove(tabID)
      thumbnails.provide(image.cgImage, for: tabID)
      if let file = file(for: tabID), let directory { write(image, to: file, in: directory) }
    }
    revision &+= 1
  }

  public func expectCapture(for tabID: String) {
    thumbnails.expect(tabID)
  }

  public func captureFailed(for tabID: String) {
    thumbnails.provide(nil, for: tabID)
  }

  public func sharedThumbnails(fallingBackTo locate: @escaping TabThumbnails.Locate) -> TabThumbnails {
    thumbnails.fallBack(to: locate)
    missing.removeAll()
    return thumbnails
  }

  public func remove(_ tabID: String) {
    memory.remove(tabID)
    slots.removeValue(forKey: tabID)?.image = nil
    privateIDs.remove(tabID)
    loading.remove(tabID)
    missing.remove(tabID)
    thumbnails.forget(tabID)
    if let file = file(for: tabID) { Task { await Self.delete(file) } }
    revision &+= 1
  }

  public func forgetPrivate() {
    for id in privateIDs {
      forgetMemory(id)
      thumbnails.forget(id)
    }
    privateIDs.removeAll()
    revision &+= 1
  }

  public func removeAll() async -> Bool {
    for id in memory.keys { memory.remove(id) }
    for slot in slots.values { slot.image = nil }
    slots.removeAll()
    privateIDs.removeAll()
    loading.removeAll()
    missing.removeAll()
    thumbnails.removeAll()
    revision &+= 1
    guard let directory else { return true }
    for write in Array(writes.values) { await write.value }
    await Self.prune(directory, keeping: [], limit: 0)
    return TabFileName.noneLeft(extension: "jpg", in: directory)
  }

  public func trimMemory(keeping live: Set<String>) {
    for id in memory.keys where !live.contains(id) { forgetMemory(id) }
    thumbnails.removeAll()
  }

  public func pruneDisk(keeping tabIDs: Set<String>) {
    guard let directory else { return }
    let kept = Set(tabIDs.compactMap { TabFileName.make($0, extension: "jpg") })
    Task { await Self.prune(directory, keeping: kept, limit: Self.diskLimit) }
  }

  public nonisolated static func file(for tabID: String, in directory: URL?) -> URL? {
    guard let directory, let name = TabFileName.make(tabID, extension: "jpg") else { return nil }
    return directory.appending(path: name)
  }

  public nonisolated static func cost(of image: UIImage) -> Int {
    if let cgImage = image.cgImage { return TabThumbnails.cost(of: cgImage) }
    return Int(image.size.width * image.scale * image.size.height * image.scale * 4)
  }

  private func slot(for tabID: String) -> SnapshotSlot {
    if let slot = slots[tabID] { return slot }
    let slot = SnapshotSlot()
    slots[tabID] = slot
    return slot
  }

  private func remember(_ image: UIImage, for tabID: String) {
    let evicted = memory.insert(image, for: tabID, cost: Self.cost(of: image))
    for id in evicted { slots[id]?.image = nil }
    slot(for: tabID).image = memory.peek(tabID).map { Image(uiImage: $0) }
  }

  private func forgetMemory(_ tabID: String) {
    memory.remove(tabID)
    slots[tabID]?.image = nil
  }

  private func load(_ tabID: String) {
    guard !privateIDs.contains(tabID), !missing.contains(tabID), !loading.contains(tabID), file(for: tabID) != nil else { return }
    loading.insert(tabID)
    let thumbnails = thumbnails
    Task { [weak self] in
      let image = await thumbnails.load(tabID, maxPixel: Self.pixelWidth)
      self?.loaded(image, for: tabID)
    }
  }

  private func loaded(_ image: CGImage?, for tabID: String) {
    guard loading.remove(tabID) != nil, memory.peek(tabID) == nil else { return }
    guard let image else {
      missing.insert(tabID)
      return
    }
    remember(UIImage(cgImage: image), for: tabID)
    revision &+= 1
  }

  private func write(_ image: UIImage, to file: URL, in directory: URL) {
    let id = UUID()
    writes[id] = Task { [weak self] in
      await Self.write(image, to: file, in: directory)
      self?.writes[id] = nil
    }
  }

  private func file(for tabID: String) -> URL? {
    Self.file(for: tabID, in: directory)
  }

  @concurrent
  private nonisolated static func write(_ image: UIImage, to file: URL, in directory: URL) async {
    guard let data = image.jpegData(compressionQuality: 0.72), data.count <= longestFile else { return }
    try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try? data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
  }

  @concurrent
  private nonisolated static func delete(_ file: URL) async {
    try? FileManager.default.removeItem(at: file)
  }

  @concurrent
  nonisolated static func prune(_ directory: URL, keeping kept: Set<String>, limit: Int) async {
    let keys: Set<URLResourceKey> = [.contentModificationDateKey, .fileSizeKey]
    guard let files = try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: Array(keys)) else { return }
    var survivors: [(file: URL, date: Date, size: Int)] = []
    for file in files where file.pathExtension == "jpg" {
      guard kept.contains(file.lastPathComponent) else {
        try? FileManager.default.removeItem(at: file)
        continue
      }
      let values = try? file.resourceValues(forKeys: keys)
      survivors.append((file, values?.contentModificationDate ?? .distantPast, values?.fileSize ?? 0))
    }
    var total = survivors.reduce(0) { $0 + $1.size }
    for survivor in survivors.sorted(by: { $0.date < $1.date }) where total > limit {
      try? FileManager.default.removeItem(at: survivor.file)
      total -= survivor.size
    }
  }
}
#endif
