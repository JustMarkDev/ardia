import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

public enum FaviconPlate: Sendable {
  case light
  case dark

  var fill: RGBA {
    switch self {
    case .light: RGBA(.white, alpha: 0.92)
    case .dark: RGBA(.black, alpha: 0.78)
    }
  }
}

public nonisolated enum FaviconSize {
  public static let bar: CGFloat = 16
  public static let pill: CGFloat = 13
  public static let row: CGFloat = 20
  public static let tile: CGFloat = 28
  public static let pin: CGFloat = 52
  public static let placeholder: CGFloat = 44
  public static let shareHeader: CGFloat = 40

  public static let cornerShare: CGFloat = 0.26
  public static let plateInset: CGFloat = 0.14
  public static let letterShare: CGFloat = 0.56
  public static let globeShare: CGFloat = 0.6
}

public struct Favicon: View {
  let image: Image?
  let plate: FaviconPlate?
  let pageURL: String?
  let size: CGFloat

  #if canImport(UIKit)
  @State private var fetched: UIImage?
  #endif

  public init(image: Image?, plate: FaviconPlate? = nil, pageURL: String?, size: CGFloat) {
    self.image = image
    self.plate = plate
    self.pageURL = pageURL
    self.size = size
    #if canImport(UIKit)
    _fetched = State(initialValue: image == nil ? FaviconLoader.cached(for: pageURL) : nil)
    #endif
  }

  public var body: some View {
    let shape = RoundedRectangle(cornerRadius: size * FaviconSize.cornerShare, style: .continuous)
    Group {
      if let resolved = resolvedImage {
        resolved
          .resizable()
          .interpolation(.high)
          .scaledToFit()
          .padding(plate == nil ? 0 : size * FaviconSize.plateInset)
          .background(plate?.fill.color ?? .clear, in: shape)
      } else {
        MonogramTile(monogram: Monogram(pageURL: pageURL), size: size)
      }
    }
    .frame(width: size, height: size)
    .clipShape(shape)
    .accessibilityHidden(true)
    #if canImport(UIKit)
    .task(id: pageURL) {
      guard image == nil else { return }
      if let hit = FaviconLoader.cached(for: pageURL) {
        fetched = hit
        return
      }
      fetched = nil
      if let loaded = await FaviconLoader.load(for: pageURL) {
        fetched = loaded
      }
    }
    #endif
  }

  private var resolvedImage: Image? {
    if let image { return image }
    #if canImport(UIKit)
    return fetched.map(Image.init(uiImage:))
    #else
    return nil
    #endif
  }
}

#if canImport(UIKit)
private enum FaviconLoader {
  private static let cache: NSCache<NSString, UIImage> = {
    let cache = NSCache<NSString, UIImage>()
    cache.countLimit = 256
    return cache
  }()
  private static var failed = Set<String>()
  private static var inFlight: [String: Task<UIImage?, Never>] = [:]
  private static let maxBytes = 512 * 1024

  static func cached(for pageURL: String?) -> UIImage? {
    guard let host = publicHost(for: pageURL) else { return nil }
    return cache.object(forKey: host as NSString)
  }

  static func load(for pageURL: String?) async -> UIImage? {
    guard let host = publicHost(for: pageURL) else { return nil }
    if let hit = cache.object(forKey: host as NSString) { return hit }
    if failed.contains(host) { return nil }
    if let existing = inFlight[host] { return await existing.value }
    let task = Task<UIImage?, Never> {
      let candidates = faviconURLs(for: host)
      for url in candidates {
        if Task.isCancelled { return nil }
        if let image = await fetchImage(from: url) {
          return image
        }
      }
      return nil
    }
    inFlight[host] = task
    let result = await task.value
    inFlight[host] = nil
    if let result {
      cache.setObject(result, forKey: host as NSString)
    } else {
      failed.insert(host)
    }
    return result
  }

  private static func publicHost(for pageURL: String?) -> String? {
    guard let pageURL, let url = URL(string: pageURL),
      let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http",
      let host = url.host?.lowercased(), !host.isEmpty, host.contains("."),
      host != "localhost", !host.hasSuffix(".local"), !host.hasSuffix(".internal")
    else { return nil }
    return host
  }

  private static func faviconURLs(for host: String) -> [URL] {
    var urls: [URL] = []
    var components = URLComponents()
    components.scheme = "https"
    components.host = "www.google.com"
    components.path = "/s2/favicons"
    components.queryItems = [
      URLQueryItem(name: "domain", value: host),
      URLQueryItem(name: "sz", value: "128"),
    ]
    if let google = components.url { urls.append(google) }
    var direct = URLComponents()
    direct.scheme = "https"
    direct.host = host
    direct.path = "/favicon.ico"
    if let ico = direct.url { urls.append(ico) }
    return urls
  }

  private static func fetchImage(from url: URL) async -> UIImage? {
    var request = URLRequest(url: url, cachePolicy: .returnCacheDataElseLoad, timeoutInterval: 6)
    request.httpShouldHandleCookies = false
    guard let (data, response) = try? await URLSession.shared.data(for: request),
      let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
      !data.isEmpty, data.count <= maxBytes,
      let image = UIImage(data: data),
      image.size.width > 1, image.size.height > 1
    else { return nil }
    return image
  }
}
#endif

private struct MonogramTile: View {
  let monogram: Monogram
  let size: CGFloat

  var body: some View {
    ZStack {
      LinearGradient(colors: monogram.colors.map { RGBA($0).color }, startPoint: .top, endPoint: .bottom)
      if let letter = monogram.letter {
        Text(String(letter))
          .font(.system(size: size * FaviconSize.letterShare, weight: .semibold))
          .foregroundStyle(.white)
          .minimumScaleFactor(0.5)
      } else {
        Image(systemName: "globe")
          .font(.system(size: size * FaviconSize.globeShare))
          .foregroundStyle(.white)
      }
    }
  }
}

#Preview("Favicon") {
  HStack(spacing: Spacing.small) {
    Favicon(image: nil, pageURL: "https://www.github.com/ardia", size: FaviconSize.pin)
    Favicon(image: nil, pageURL: "https://apple.com", size: FaviconSize.placeholder)
    Favicon(image: nil, pageURL: nil, size: FaviconSize.placeholder)
    Favicon(image: Image(systemName: "star.fill"), plate: .light, pageURL: nil, size: FaviconSize.placeholder)
    Favicon(image: nil, pageURL: "https://example.org", size: FaviconSize.row)
  }
  .padding()
}
