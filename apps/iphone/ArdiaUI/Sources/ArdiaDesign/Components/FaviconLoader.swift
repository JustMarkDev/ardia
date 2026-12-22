import CoreGraphics
import Foundation
import ImageIO

public final class FaviconLoader {
  public typealias Fetch = @Sendable (URL) async -> Data?

  public static let shared = FaviconLoader(fetch: FaviconLoader.fetch(from: FaviconLoader.session()))

  nonisolated static let largestFile = 512 * 1024
  nonisolated static let largestSide = 4096
  nonisolated static let shownSide = 192
  nonisolated static let mostImages = 256

  private let fetch: Fetch
  private var images: [String: CGImage] = [:]
  private var order: [String] = []
  private var failed = Set<String>()
  private var loading: [String: Task<CGImage?, Never>] = [:]

  init(fetch: @escaping Fetch) {
    self.fetch = fetch
  }

  public func cached(for pageURL: String?) -> CGImage? {
    Self.siteHost(of: pageURL).flatMap { images[$0] }
  }

  public func load(for pageURL: String?, isPrivate: Bool) async -> CGImage? {
    guard let host = Self.siteHost(of: pageURL) else { return nil }
    if let image = images[host] { return image }
    guard !isPrivate, !failed.contains(host) else { return nil }
    if let running = loading[host] { return await running.value }
    let fetch = fetch
    let task = Task { () -> CGImage? in
      for address in Self.addresses(for: host) {
        if let data = await fetch(address), let image = await Self.decode(data) { return image }
      }
      return nil
    }
    loading[host] = task
    let image = await task.value
    loading[host] = nil
    if let image { keep(image, for: host) } else { failed.insert(host) }
    return image
  }

  private func keep(_ image: CGImage, for host: String) {
    if images.updateValue(image, forKey: host) == nil { order.append(host) }
    if order.count > Self.mostImages { images[order.removeFirst()] = nil }
  }

  nonisolated static func siteHost(of pageURL: String?) -> String? {
    guard let pageURL, let url = URL(string: pageURL),
      let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http",
      let host = url.host()?.lowercased(), host.contains("."),
      !host.hasSuffix(".localhost"), !host.hasSuffix(".local"), !host.hasSuffix(".internal")
    else { return nil }
    return host
  }

  nonisolated static func addresses(for host: String) -> [URL] {
    ["/apple-touch-icon.png", "/favicon.ico"].compactMap { path in
      var address = URLComponents()
      address.scheme = "https"
      address.host = host
      address.path = path
      return address.url
    }
  }

  @concurrent
  nonisolated static func decode(_ data: Data) async -> CGImage? {
    let options = [kCGImageSourceShouldCache: false] as CFDictionary
    guard data.count <= largestFile, let source = CGImageSourceCreateWithData(data as CFData, options) else { return nil }
    let sizes = (0..<min(CGImageSourceGetCount(source), 32)).compactMap { index -> (index: Int, side: Int)? in
      guard let properties = CGImageSourceCopyPropertiesAtIndex(source, index, options) as? [CFString: Any],
        let width = properties[kCGImagePropertyPixelWidth] as? Int, let height = properties[kCGImagePropertyPixelHeight] as? Int,
        min(width, height) > 1, max(width, height) <= largestSide
      else { return nil }
      return (index, max(width, height))
    }
    guard let largest = sizes.max(by: { $0.side < $1.side }) else { return nil }
    let shown = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceThumbnailMaxPixelSize: min(largest.side, shownSide),
    ] as CFDictionary
    return CGImageSourceCreateThumbnailAtIndex(source, largest.index, shown)
  }

  static func session() -> URLSession {
    URLCache.shared.removeAllCachedResponses()
    let folder = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.appending(path: "SiteIcons", directoryHint: .isDirectory)
    let configuration = URLSessionConfiguration.ephemeral
    configuration.urlCache = URLCache(memoryCapacity: 0, diskCapacity: 8 * 1024 * 1024, directory: folder)
    configuration.requestCachePolicy = .returnCacheDataElseLoad
    configuration.timeoutIntervalForRequest = 6
    configuration.httpCookieStorage = nil
    configuration.httpShouldSetCookies = false
    configuration.urlCredentialStorage = nil
    return URLSession(configuration: configuration)
  }

  nonisolated static func fetch(from session: URLSession) -> Fetch {
    { address in
      guard let (data, response) = try? await session.data(from: address),
        let status = (response as? HTTPURLResponse)?.statusCode, (200..<300).contains(status), data.count <= largestFile
      else { return nil }
      return data
    }
  }
}
