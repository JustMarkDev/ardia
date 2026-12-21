import ArdiaDesign
import ArdiaSystem
import Foundation
import Synchronization

#if canImport(UIKit)
import UIKit
#endif

public nonisolated final class SiteIcons: Sendable {
  public static let side: CGFloat = 60
  public static let cacheLimit = 256

  private struct Cache {
    var data: [String: Data] = [:]
    var order: [String] = []
  }

  public struct Rendered: Sendable {
    let data: [String: Data]

    public func icon(for pageURL: String) -> Data? {
      data[SiteIcons.key(pageURL)]
    }
  }

  private let cache = Mutex(Cache())
  private let renderer: @Sendable (String) -> Data?

  public init(renderer: @escaping @Sendable (String) -> Data? = SiteIcons.render(pageURL:)) {
    self.renderer = renderer
  }

  public var count: Int { cache.withLock { $0.data.count } }

  public func cachedIcon(for pageURL: String) -> Data? {
    let key = Self.key(pageURL)
    return cache.withLock { $0.data[key] }
  }

  @concurrent
  public func prepare(_ pageURLs: [String]) async -> Rendered {
    var rendered: [String: Data] = [:]
    var seen = Set<String>()
    for url in pageURLs {
      guard !Task.isCancelled else { break }
      let key = Self.key(url)
      guard seen.insert(key).inserted else { continue }
      if let cached = cache.withLock({ $0.data[key] }) {
        rendered[key] = cached
      } else if let data = renderer(url) {
        store(data, for: key)
        rendered[key] = data
      }
    }
    return Rendered(data: rendered)
  }

  fileprivate static func key(_ pageURL: String) -> String {
    Monogram.host(of: pageURL) ?? ""
  }

  private func store(_ data: Data, for key: String) {
    cache.withLock { cache in
      guard cache.data.updateValue(data, forKey: key) == nil else { return }
      cache.order.append(key)
      if cache.order.count > Self.cacheLimit {
        cache.data[cache.order.removeFirst()] = nil
      }
    }
  }

  public static func render(pageURL: String) -> Data? {
    #if canImport(UIKit)
    let monogram = Monogram(pageURL: pageURL)
    let format = UIGraphicsImageRendererFormat()
    format.scale = 2
    format.opaque = false
    let bounds = CGRect(x: 0, y: 0, width: side, height: side)
    let data = UIGraphicsImageRenderer(bounds: bounds, format: format).pngData { context in
      UIBezierPath(roundedRect: bounds, cornerRadius: side * FaviconSize.cornerShare).addClip()
      let colors = monogram.colors.map { CGColor(srgbRed: $0.red, green: $0.green, blue: $0.blue, alpha: 1) } as CFArray
      if let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: colors, locations: nil) {
        context.cgContext.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: 0, y: side), options: [])
      }
      if let letter = monogram.letter {
        let text = NSAttributedString(
          string: String(letter),
          attributes: [.font: UIFont.systemFont(ofSize: side * FaviconSize.letterShare, weight: .semibold), .foregroundColor: UIColor.white])
        let size = text.size()
        text.draw(at: CGPoint(x: (side - size.width) / 2, y: (side - size.height) / 2))
      } else if let globe = UIImage(systemName: "globe", withConfiguration: UIImage.SymbolConfiguration(pointSize: side * FaviconSize.globeShare))?
        .withTintColor(.white, renderingMode: .alwaysOriginal)
      {
        globe.draw(at: CGPoint(x: (side - globe.size.width) / 2, y: (side - globe.size.height) / 2))
      }
    }
    return data.isEmpty ? nil : data
    #else
    return nil
    #endif
  }
}
