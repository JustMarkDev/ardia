import CoreGraphics
import Foundation
import ImageIO
import Synchronization
import Testing
import UniformTypeIdentifiers
@testable import ArdiaDesign

@Suite struct CostCacheTests {
  @Test func `the least recently used entries go first once the cost limit is passed`() {
    var cache = CostCache<String>(limit: 100)
    cache.insert("a", for: "a", cost: 40)
    cache.insert("b", for: "b", cost: 40)
    #expect(cache.value(for: "a") == "a")
    let evicted = cache.insert("c", for: "c", cost: 40)
    #expect(evicted == ["b"])
    #expect(cache.totalCost == 80)
    #expect(cache.keys == ["a", "c"])
    #expect(cache.insert("d", for: "d", cost: 90) == ["a", "c"])
    #expect(cache.keys == ["d"])
  }

  @Test func `replacing an entry recounts its cost, and one bigger than the limit is never kept`() {
    var cache = CostCache<Int>(limit: 100)
    cache.insert(1, for: "a", cost: 60)
    cache.insert(2, for: "a", cost: 30)
    #expect(cache.totalCost == 30)
    #expect(cache.peek("a") == 2)
    #expect(cache.insert(3, for: "a", cost: 101).isEmpty)
    #expect(cache.peek("a") == nil)
    #expect(cache.totalCost == 0)
    cache.insert(4, for: "b", cost: 10)
    #expect(cache.removeAll { $0 == "b" } == ["b"])
    #expect(cache.count == 0)
  }
}

@Suite(.timeLimit(.minutes(1))) struct TabThumbnailsTests {
  let directory = FileManager.default.temporaryDirectory.appending(path: "thumbnails-\(UUID().uuidString)", directoryHint: .isDirectory)

  func page(_ name: String, width: Int, height: Int) throws -> URL {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let context = try #require(CGContext(
      data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
    context.setFillColor(red: 0.2, green: 0.4, blue: 0.8, alpha: 1)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    let image = try #require(context.makeImage())
    let file = directory.appending(path: name)
    let destination = try #require(CGImageDestinationCreateWithURL(file as CFURL, UTType.jpeg.identifier as CFString, 1, nil))
    CGImageDestinationAddImage(destination, image, nil)
    #expect(CGImageDestinationFinalize(destination))
    return file
  }

  @Test func `a tall page decodes to the card's width, not to its longest side`() async throws {
    defer { try? FileManager.default.removeItem(at: directory) }
    let file = try page("a.jpg", width: 400, height: 868)
    let thumbnails = TabThumbnails { _ in file }
    let image = try #require(await thumbnails.load("a", maxPixel: 200))
    #expect(image.width == 200)
    #expect(image.height == 434)
    let full = try #require(await TabThumbnails { _ in file }.load("a", maxPixel: 2000))
    #expect(full.width == 400)
  }

  @Test func `decoded pages are capped by their bytes, oldest first`() async throws {
    defer { try? FileManager.default.removeItem(at: directory) }
    let files = ["a": try page("a.jpg", width: 100, height: 200), "b": try page("b.jpg", width: 100, height: 200)]
    let probe = try #require(await TabThumbnails { files[$0] }.load("a", maxPixel: 100))
    let one = TabThumbnails.cost(of: probe)
    let thumbnails = TabThumbnails(costLimit: one + one / 2) { files[$0] }
    _ = await thumbnails.load("a", maxPixel: 100)
    _ = await thumbnails.load("b", maxPixel: 100)
    #expect(thumbnails.totalCost == one)
    #expect(thumbnails.cached("a", version: TabThumbnails.version(of: try #require(files["a"]))) == nil)
    #expect(thumbnails.cached("b", version: TabThumbnails.version(of: try #require(files["b"]))) != nil)
  }

  @Test func `a card that asks while its tab is being captured gets the capture, not a stale or missing file`() async throws {
    defer { try? FileManager.default.removeItem(at: directory) }
    let stale = try page("stale.jpg", width: 100, height: 200)
    let fresh = try #require(CGImageSourceCreateWithURL(try page("fresh.jpg", width: 60, height: 120) as CFURL, nil).flatMap { CGImageSourceCreateImageAtIndex($0, 0, nil) })
    let thumbnails = TabThumbnails(waitForCapture: { try? await Task.sleep(for: .seconds(3600)) }) { _ in stale }
    let previous = try #require(CGImageSourceCreateWithURL(stale as CFURL, nil).flatMap { CGImageSourceCreateImageAtIndex($0, 0, nil) })
    thumbnails.provide(previous, for: "a")
    thumbnails.expect("a")
    async let waited = thumbnails.load("a", maxPixel: 100)
    while !thumbnails.isAwaited("a"), !Task.isCancelled { await Task.yield() }
    thumbnails.provide(fresh, for: "a")
    #expect(await waited?.width == 60)
    #expect(await thumbnails.load("a", maxPixel: 100)?.width == 60)
    thumbnails.forget("a")
    #expect(await thumbnails.load("a", maxPixel: 100)?.width == 100)
  }

  @Test func `a capture that never arrives holds a card back only briefly, and a fallback folder fills in for missing files`() async throws {
    defer { try? FileManager.default.removeItem(at: directory) }
    let demo = try page("demo.jpg", width: 80, height: 160)
    let waits = Mutex(0)
    let thumbnails = TabThumbnails(waitForCapture: { waits.withLock { $0 += 1 } }) { _ in directory.appending(path: "missing.jpg") }
    #expect(await thumbnails.load("a", maxPixel: 80) == nil)
    thumbnails.fallBack { $0 == "a" ? demo : nil }
    thumbnails.expect("a")
    #expect(await thumbnails.load("a", maxPixel: 80)?.width == 80)
    #expect(waits.withLock { $0 } == 1)
    #expect(TabThumbnails.freshWait == .milliseconds(400))
    #expect(await thumbnails.load("b", maxPixel: 80) == nil)
  }
}
