import CoreGraphics
import Foundation
import ImageIO
import Synchronization

nonisolated public final class TabThumbnails: Sendable {
  public typealias Locate = @Sendable (String) -> URL?

  public static let defaultCostLimit = 48 * 1024 * 1024

  public static let freshWait = Duration.milliseconds(400)

  private struct Arrivals {
    var expected: Set<String> = []
    var waiters: [String: [UUID: CheckedContinuation<CGImage?, Never>]] = [:]
  }

  private let locate: Locate
  private let waitForCapture: @Sendable () async -> Void
  private let fallback = Mutex<Locate?>(nil)
  private let cache: Mutex<CostCache<CGImage>>
  private let arrivals = Mutex(Arrivals())

  public convenience init(costLimit: Int = TabThumbnails.defaultCostLimit, locate: @escaping Locate = { _ in nil }) {
    self.init(costLimit: costLimit, waitForCapture: { try? await Task.sleep(for: TabThumbnails.freshWait) }, locate: locate)
  }

  init(costLimit: Int = TabThumbnails.defaultCostLimit, waitForCapture: @escaping @Sendable () async -> Void, locate: @escaping Locate) {
    self.locate = locate
    self.waitForCapture = waitForCapture
    cache = Mutex(CostCache(limit: costLimit))
  }

  public func fallBack(to locate: @escaping Locate) {
    fallback.withLock { $0 = locate }
  }

  public func expect(_ id: String) {
    arrivals.withLock { _ = $0.expected.insert(id) }
  }

  func isAwaited(_ id: String) -> Bool {
    arrivals.withLock { $0.waiters[id]?.isEmpty == false }
  }

  public func provide(_ image: CGImage?, for id: String) {
    if let image {
      cache.withLock { cache in
        _ = cache.removeAll { $0.hasPrefix(id + "|") }
        _ = cache.insert(image, for: Self.freshKey(id), cost: Self.cost(of: image))
      }
    }
    let waiting = arrivals.withLock { arrivals in
      arrivals.expected.remove(id)
      return arrivals.waiters.removeValue(forKey: id) ?? [:]
    }
    for continuation in waiting.values { continuation.resume(returning: image) }
  }

  public var totalCost: Int { cache.withLock { $0.totalCost } }

  public func cached(_ id: String, version: String) -> CGImage? {
    cache.withLock { $0.peek(Self.key(id, version)) }
  }

  public func latest(_ id: String) -> CGImage? {
    cache.withLock { cache in
      cache.keys.last { $0.hasPrefix(id + "|") }.flatMap { cache.peek($0) }
    }
  }

  public func forget(_ id: String) {
    provide(nil, for: id)
    cache.withLock { cache in
      _ = cache.removeAll { $0.hasPrefix(id + "|") }
    }
  }

  public func removeAll() {
    cache.withLock { cache in
      _ = cache.removeAll { _ in true }
    }
  }

  @concurrent
  public func load(_ id: String, maxPixel: Int) async -> CGImage? {
    if arrivals.withLock({ $0.expected.contains(id) }), let arrived = await arrival(of: id) { return arrived }
    if let fresh = cache.withLock({ $0.value(for: Self.freshKey(id)) }) { return fresh }
    guard let url = file(for: id) else { return nil }
    let version = Self.version(of: url)
    let key = Self.key(id, version)
    if let hit = cache.withLock({ $0.value(for: key) }) { return hit }
    guard !Task.isCancelled, let image = Self.decode(url, width: maxPixel) else { return nil }
    cache.withLock { cache in
      _ = cache.removeAll { $0.hasPrefix(id + "|") && $0 != key && $0 != Self.freshKey(id) }
      _ = cache.insert(image, for: key, cost: Self.cost(of: image))
    }
    return image
  }

  public static func cost(of image: CGImage) -> Int {
    image.bytesPerRow * image.height
  }

  public static func version(of url: URL) -> String {
    let values = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey])
    let stamp = values?.contentModificationDate?.timeIntervalSince1970 ?? 0
    return "\(Int(stamp * 1000))-\(values?.fileSize ?? 0)"
  }

  private func file(for id: String) -> URL? {
    if let primary = locate(id), FileManager.default.fileExists(atPath: primary.path(percentEncoded: false)) { return primary }
    return fallback.withLock { $0 }?(id)
  }

  private func arrival(of id: String) async -> CGImage? {
    let ticket = UUID()
    return await withTaskGroup(of: CGImage?.self) { group in
      group.addTask {
        await withCheckedContinuation { continuation in
          let waiting = self.arrivals.withLock { arrivals in
            guard arrivals.expected.contains(id) else { return false }
            arrivals.waiters[id, default: [:]][ticket] = continuation
            return true
          }
          if !waiting { continuation.resume(returning: nil) }
        }
      }
      group.addTask {
        await self.waitForCapture()
        let waiter = self.arrivals.withLock { arrivals in
          arrivals.expected.remove(id)
          return arrivals.waiters[id]?.removeValue(forKey: ticket)
        }
        waiter?.resume(returning: nil)
        return nil
      }
      let first = await group.next() ?? nil
      group.cancelAll()
      let waiter = self.arrivals.withLock { $0.waiters[id]?.removeValue(forKey: ticket) }
      waiter?.resume(returning: nil)
      return first
    }
  }

  static func freshKey(_ id: String) -> String {
    id + "|fresh"
  }

  static func key(_ id: String, _ version: String) -> String {
    id + "|" + version
  }

  static func decode(_ url: URL, width: Int) -> CGImage? {
    let sourceOptions = [kCGImageSourceShouldCache: false] as CFDictionary
    guard let source = CGImageSourceCreateWithURL(url as CFURL, sourceOptions) else { return nil }
    let options = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceThumbnailMaxPixelSize: longestSide(of: source, width: max(width, 16)),
    ] as CFDictionary
    return CGImageSourceCreateThumbnailAtIndex(source, 0, options)
  }

  static func longestSide(of source: CGImageSource, width: Int) -> Int {
    guard let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let pixelWidth = properties[kCGImagePropertyPixelWidth] as? Int,
      let pixelHeight = properties[kCGImagePropertyPixelHeight] as? Int,
      pixelWidth > 0, pixelHeight > 0
    else { return width }
    let scaled = Int((Double(width) * Double(max(pixelWidth, pixelHeight)) / Double(pixelWidth)).rounded(.up))
    return min(scaled, max(pixelWidth, pixelHeight))
  }
}
