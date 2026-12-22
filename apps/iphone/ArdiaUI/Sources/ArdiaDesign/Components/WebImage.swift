import CoreGraphics
import Foundation
import ImageIO

nonisolated public enum WebImage {
  public static let largestPictureSide = 16_384
  static let mostPixels = 64_000_000

  @concurrent
  public static func decode(_ data: Data, shownSide: Int, largestSide: Int) async -> CGImage? {
    let options = [kCGImageSourceShouldCache: false] as CFDictionary
    guard let source = CGImageSourceCreateWithData(data as CFData, options) else { return nil }
    let sizes = (0..<min(CGImageSourceGetCount(source), 32)).compactMap { index -> (index: Int, side: Int)? in
      guard let properties = CGImageSourceCopyPropertiesAtIndex(source, index, options) as? [CFString: Any],
        let width = properties[kCGImagePropertyPixelWidth] as? Int, let height = properties[kCGImagePropertyPixelHeight] as? Int,
        min(width, height) > 1, max(width, height) <= largestSide, width * height <= mostPixels
      else { return nil }
      return (index, max(width, height))
    }
    guard let largest = sizes.max(by: { $0.side < $1.side }) else { return nil }
    let shown = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceThumbnailMaxPixelSize: min(largest.side, shownSide),
    ] as CFDictionary
    return CGImageSourceCreateThumbnailAtIndex(source, largest.index, shown)
  }
}
