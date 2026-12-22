import CoreGraphics
import Foundation
import ImageIO
import Synchronization
import Testing
import UniformTypeIdentifiers
@testable import ArdiaDesign

@Suite struct FaviconLoaderTests {
  nonisolated final class Web: Sendable {
    let asked = Mutex<[String]>([])
    let answers: [String: Data]

    init(_ answers: [String: Data] = [:]) { self.answers = answers }

    var fetch: FaviconLoader.Fetch {
      { address in
        self.asked.withLock { $0.append(address.absoluteString) }
        return self.answers[address.absoluteString]
      }
    }
  }

  static func picture(side: Int) throws -> Data {
    let context = try #require(CGContext(
      data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
    context.fill(CGRect(x: 0, y: 0, width: side, height: side))
    let data = NSMutableData()
    let destination = try #require(CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil))
    CGImageDestinationAddImage(destination, try #require(context.makeImage()), nil)
    #expect(CGImageDestinationFinalize(destination))
    return data as Data
  }

  @Test func onlyTheSiteItselfIsAsked() async {
    let web = Web()
    let loader = FaviconLoader(fetch: web.fetch)
    #expect(await loader.load(for: "https://news.example/story?id=4", isPrivate: false) == nil)
    #expect(web.asked.withLock { $0 } == ["https://news.example/apple-touch-icon.png", "https://news.example/favicon.ico"])
    #expect(await loader.load(for: "https://news.example/other", isPrivate: false) == nil)
    #expect(web.asked.withLock { $0.count } == 2)
  }

  @Test func incognitoNeverAsksForAnIcon() async throws {
    let web = Web(["https://news.example/favicon.ico": try Self.picture(side: 32)])
    let loader = FaviconLoader(fetch: web.fetch)
    #expect(await loader.load(for: "https://news.example/", isPrivate: true) == nil)
    #expect(web.asked.withLock { $0.isEmpty })
    #expect(await loader.load(for: "https://news.example/", isPrivate: false)?.width == 32)
    #expect(await loader.load(for: "https://news.example/", isPrivate: true)?.width == 32)
    #expect(web.asked.withLock { $0.count } == 2)
  }

  @Test(arguments: ["http://router/", "http://localhost/", "https://printer.local/", "https://api.internal/", "ardia://a.example/", "data:text/html,a.example", ""])
  func otherAddressesAreNotAsked(address: String) async {
    let web = Web()
    #expect(await FaviconLoader(fetch: web.fetch).load(for: address, isPrivate: false) == nil)
    #expect(web.asked.withLock { $0.isEmpty })
  }

  static func scratch() -> URL {
    FileManager.default.temporaryDirectory.appending(path: "favicons-\(UUID().uuidString)/SiteIcons", directoryHint: .isDirectory)
  }

  static func exists(_ url: URL) -> Bool { FileManager.default.fileExists(atPath: url.path(percentEncoded: false)) }

  @Test func clearingLeavesNoIconInMemoryOrOnDisk() async throws {
    let folder = Self.scratch()
    let web = Web(["https://news.example/favicon.ico": try Self.picture(side: 32)])
    let loader = FaviconLoader(files: FaviconFiles(folder: folder), fetch: web.fetch)
    #expect(await loader.load(for: "https://news.example/", isPrivate: false) != nil)
    #expect(await loader.load(for: "https://none.example/", isPrivate: false) == nil)
    #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path(percentEncoded: false)).count == 1)
    let relaunched = FaviconLoader(files: FaviconFiles(folder: folder), fetch: web.fetch)
    #expect(await relaunched.load(for: "https://news.example/", isPrivate: false) != nil)
    #expect(web.asked.withLock { $0.count } == 4)

    #expect(await loader.forget())
    #expect(!Self.exists(folder))
    #expect(loader.cached(for: "https://news.example/") == nil)
    #expect(await loader.load(for: "https://none.example/", isPrivate: false) == nil)
    #expect(web.asked.withLock { $0.count } == 6)
    #expect(await loader.load(for: "https://news.example/", isPrivate: false) != nil)
    #expect(web.asked.withLock { $0.count } == 8)
    #expect(await loader.forget())
  }

  @Test func anIconThatArrivesAfterClearingIsNotKept() async throws {
    let folder = Self.scratch()
    let picture = try Self.picture(side: 32)
    let (asked, askedNow) = AsyncStream.makeStream(of: Void.self)
    let (release, releaseNow) = AsyncStream.makeStream(of: Void.self)
    let loader = FaviconLoader(files: FaviconFiles(folder: folder)) { _ in
      askedNow.yield()
      await Task.detached { for await _ in release { break } }.value
      return picture
    }
    let late = Task { await loader.load(for: "https://news.example/", isPrivate: false) }
    for await _ in asked { break }
    let clearing = Task { await loader.forget() }
    while loader.generation == 0 { await Task.yield() }
    releaseNow.finish()
    #expect(await clearing.value)
    #expect(await late.value == nil)
    #expect(loader.cached(for: "https://news.example/") == nil)
    #expect(!Self.exists(folder))
  }

  @Test func onlyListedSitesKeepTheirStoredIcon() async throws {
    let folder = Self.scratch()
    let picture = try Self.picture(side: 32)
    let hosts = ["listed.example", "port.example", "gone.example"]
    let web = Web(Dictionary(uniqueKeysWithValues: hosts.map { ("https://\($0)/favicon.ico", picture) }))
    let files = FaviconFiles(folder: folder)
    let loader = FaviconLoader(files: files, fetch: web.fetch)
    for host in hosts { #expect(await loader.load(for: "https://\(host)/page", isPrivate: false) != nil) }
    await loader.dropUnlisted { nil }
    #expect(await files.data(for: "gone.example") != nil)
    await loader.dropUnlisted { ["https://LISTED.example", "http://port.example:8080"] }
    #expect(await files.data(for: "listed.example") == picture)
    #expect(await files.data(for: "port.example") == picture)
    #expect(await files.data(for: "gone.example") == nil)
    #expect(await loader.forget())
  }

  @Test func anIconStillLoadingIsStoredOnlyForAListedSite() async throws {
    let folder = Self.scratch()
    let picture = try Self.picture(side: 32)
    let sites = ["listed", "gone", "opened"].map { "https://\($0).example/" }
    let web = Web(Dictionary(uniqueKeysWithValues: sites.map { ($0 + "apple-touch-icon.png", picture) }))
    let (release, releaseNow) = AsyncStream.makeStream(of: Void.self)
    let gate = Task.detached { for await _ in release {} }
    let files = FaviconFiles(folder: folder)
    let dropped = Mutex(false)
    let loader = FaviconLoader(files: files) { address in
      let answer = await web.fetch(address)
      await gate.value
      if address.host() == "gone.example", !dropped.withLock({ $0 }) { try? await Task.sleep(for: .seconds(20)) }
      return answer
    }
    let loading = { (site: String) async -> Task<CGImage?, Never> in
      let load = Task { await loader.load(for: site, isPrivate: false) }
      while !web.asked.withLock({ $0.contains(site + "apple-touch-icon.png") }) { await Task.yield() }
      return load
    }
    let listed = await loading(sites[0])
    let gone = await loading(sites[1])
    var opened: Task<CGImage?, Never>?
    await loader.dropUnlisted {
      opened = await loading(sites[2])
      releaseNow.finish()
      return [sites[0]]
    }
    #expect(await listed.value != nil)
    #expect(await gone.value == nil)
    #expect(await opened?.value != nil)
    #expect(await files.data(for: "listed.example") == picture)
    #expect(await files.data(for: "gone.example") == nil)
    dropped.withLock { $0 = true }
    #expect(await loader.load(for: sites[1], isPrivate: false) != nil)
    #expect(await loader.forget())
  }

  @Test func storedIconsStayInTheirFolderAndUnderTheLimit() async throws {
    let folder = Self.scratch()
    let files = FaviconFiles(folder: folder, limit: 250)
    for host in ["..", "a.example", "b.example", "c.example"] {
      #expect(files.file(for: host).deletingLastPathComponent().standardizedFileURL.path == folder.standardizedFileURL.path)
      await files.save(Data(count: 100), for: host)
      try await Task.sleep(for: .milliseconds(20))
    }
    #expect(await files.data(for: "a.example") == nil)
    #expect(await files.data(for: "c.example")?.count == 100)
    #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path(percentEncoded: false)).count == 2)
    #expect(await files.removeAll())
  }

  @Test func iconsKeptByTheEarlierCacheAreRemoved() throws {
    let folder = Self.scratch()
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    try Data("https://news.example/favicon.ico".utf8).write(to: folder.appending(path: "Cache.db"))
    _ = FaviconFiles(folder: folder)
    #expect(!Self.exists(folder))
  }

  static func decode(_ data: Data) async -> CGImage? {
    await WebImage.decode(data, shownSide: FaviconLoader.shownSide, largestSide: FaviconLoader.largestSide)
  }

  @Test func nothingIsAskedUntilTheAppGivesItACheckedFetch() async {
    #expect(await FaviconLoader().load(for: "https://news.example/", isPrivate: false) == nil)
  }

  @Test func hugeImagesAreRefusedAndLargeOnesShrink() async throws {
    #expect(await Self.decode(try Self.picture(side: 4097)) == nil)
    #expect(await Self.decode(Data("not an image".utf8)) == nil)
    #expect(await Self.decode(try Self.picture(side: 512))?.width == FaviconLoader.shownSide)
  }

  static let sessionOwners: Set<String> = [
    "ChatGPTAccount.swift", "CustomFilterLists.swift", "ResearchPageFetcher.swift", "SearchSystem.swift", "VoiceDownload.swift",
  ]

  @Test func onlyKnownFilesOpenTheirOwnConnections() throws {
    let iphone = URL(filePath: #filePath)
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    var owners = Set<String>()
    for folder in ["App", "Extensions", "ArdiaRuntime/Sources", "ArdiaUI/Sources"] {
      let files = try #require(FileManager.default.enumerator(at: iphone.appending(path: folder), includingPropertiesForKeys: nil))
      for case let file as URL in files where file.pathExtension == "swift" {
        let text = try String(contentsOf: file, encoding: .utf8)
        #expect(!text.contains("URLSession.shared") && !text.contains("AsyncImage("), "\(file.lastPathComponent): load web images with PageImageFetcher")
        if text.contains("URLSession(configuration:") { owners.insert(file.lastPathComponent) }
      }
    }
    #expect(owners == Self.sessionOwners, "An address a page chose must load through PageImageFetcher")
  }
}
