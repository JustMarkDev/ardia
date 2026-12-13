import ArdiaDesign
import ArdiaSystem
import Foundation
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

public final class SiteIcons {
  public static let side: CGFloat = 60
  public static let cacheLimit = 256

  private var cache: [String: Data] = [:]
  private var order: [String] = []

  public init() {}

  public var count: Int { cache.count }

  public func icon(for pageURL: String) -> Data? {
    let key = Monogram.host(of: pageURL) ?? ""
    if let cached = cache[key] { return cached }
    guard let data = Self.render(pageURL: pageURL) else { return nil }
    cache[key] = data
    order.append(key)
    if order.count > Self.cacheLimit {
      cache[order.removeFirst()] = nil
    }
    return data
  }

  static func render(pageURL: String) -> Data? {
    let renderer = ImageRenderer(content: Favicon(image: nil, pageURL: pageURL, size: side))
    renderer.scale = 2
    guard let image = renderer.cgImage else { return nil }
    let data = NSMutableData()
    guard let destination = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil) else { return nil }
    CGImageDestinationAddImage(destination, image, nil)
    guard CGImageDestinationFinalize(destination) else { return nil }
    return data as Data
  }
}
