import Foundation
import ImageIO
import Observation
import UIKit

@MainActor
@Observable
final class SharePreviewIconBox {
  var image: UIImage?
}

nonisolated enum SharePreviewIcon {
  static let pixelSide = 120

  static func load(from items: [NSExtensionItem], into box: SharePreviewIconBox) {
    guard let provider = items.lazy.flatMap({ $0.attachments ?? [] }).first else { return }
    let options = [NSItemProviderPreferredImageSizeKey: NSValue(cgSize: CGSize(width: pixelSide, height: pixelSide))]
    provider.loadPreviewImage(options: options) { item, _ in
      let image = thumbnail(item)
      Task { @MainActor in box.image = image }
    }
  }

  static func thumbnail(_ item: (any NSSecureCoding)?) -> UIImage? {
    let data: Data?
    switch item {
    case let image as UIImage: data = image.pngData()
    case let bytes as Data: data = bytes
    case let url as URL where url.isFileURL: data = try? Data(contentsOf: url, options: .mappedIfSafe)
    default: data = nil
    }
    guard let data, data.count <= 4 * 1024 * 1024,
      let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary)
    else { return nil }
    let options: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceThumbnailMaxPixelSize: pixelSide,
    ]
    guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary), image.width >= 16 else { return nil }
    return UIImage(cgImage: image)
  }
}
