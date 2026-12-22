import CoreGraphics
import Foundation

public final class FaviconLoader {
  public typealias Fetch = @Sendable (URL) async -> Data?

  public static let shared: FaviconLoader = {
    URLCache.shared.removeAllCachedResponses()
    return FaviconLoader(files: .standard())
  }()

  public nonisolated static let largestFile = 1024 * 1024
  nonisolated static let largestSide = 4096
  nonisolated static let shownSide = 192
  nonisolated static let mostImages = 256

  public var fetch: Fetch
  private let files: FaviconFiles?
  private var images: [String: CGImage] = [:]
  private var order: [String] = []
  private var failed = Set<String>()
  private var loading: [String: Task<CGImage?, Never>] = [:]
  private(set) var generation = 0

  init(files: FaviconFiles? = nil, fetch: @escaping Fetch = { _ in nil }) {
    self.files = files
    self.fetch = fetch
  }

  public func cached(for pageURL: String?) -> CGImage? {
    Self.siteHost(of: pageURL).flatMap { images[$0] }
  }

  public func load(for pageURL: String?, isPrivate: Bool) async -> CGImage? {
    guard let host = Self.siteHost(of: pageURL) else { return nil }
    if let image = images[host] { return image }
    guard !isPrivate, !failed.contains(host) else { return nil }
    let started = generation
    if let running = loading[host] {
      let image = await running.value
      return started == generation ? image : nil
    }
    let task = Task { await find(host) }
    loading[host] = task
    let image = await task.value
    guard started == generation else { return nil }
    loading[host] = nil
    if let image { keep(image, for: host) } else if !task.isCancelled { failed.insert(host) }
    return image
  }

  public func dropUnlisted(_ listedSites: () async -> [String]?) async {
    let running = loading
    guard let sites = await listedSites() else { return }
    let hosts = await Self.siteHosts(of: sites)
    let dropped = running.filter { !hosts.contains($0.key) }.values
    for task in dropped { task.cancel() }
    for task in dropped { _ = await task.value }
    await files?.removeAll(except: hosts)
  }

  public func forget() async -> Bool {
    generation &+= 1
    images.removeAll()
    order.removeAll()
    failed.removeAll()
    let running = Array(loading.values)
    loading.removeAll()
    URLCache.shared.removeAllCachedResponses()
    for task in running { task.cancel() }
    _ = await files?.removeAll()
    for task in running { _ = await task.value }
    return await files?.removeAll() ?? true
  }

  private func find(_ host: String) async -> CGImage? {
    if let data = await files?.data(for: host), let image = await Self.shown(data) { return image }
    for address in Self.addresses(for: host) {
      guard !Task.isCancelled else { return nil }
      guard let data = await fetch(address), let image = await Self.shown(data) else { continue }
      guard !Task.isCancelled else { return nil }
      await files?.save(data, for: host)
      return image
    }
    return nil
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

  @concurrent
  private nonisolated static func siteHosts(of sites: [String]) async -> Set<String> {
    Set(sites.compactMap(siteHost))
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

  private nonisolated static func shown(_ data: Data) async -> CGImage? {
    await WebImage.decode(data, shownSide: shownSide, largestSide: largestSide)
  }
}
