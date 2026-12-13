import CoreGraphics
import Foundation
import SwiftUI

nonisolated public struct ThemeDrawing: Hashable, Sendable {
  public var under: RGB
  public var ramp: [RGB]
  public var overlay: RGB?
  public var overlayAlpha: Double
  public var angle: Double
  public var layerAlpha: Double
  public var texture: String?
  public var grainAlpha: Double

  public init(
    under: RGB, ramp: [RGB], overlay: RGB?, overlayAlpha: Double, angle: Double, layerAlpha: Double, texture: String?, grainAlpha: Double
  ) {
    self.under = under
    self.ramp = ramp
    self.overlay = overlay
    self.overlayAlpha = overlayAlpha
    self.angle = angle
    self.layerAlpha = layerAlpha
    self.texture = texture
    self.grainAlpha = grainAlpha
  }

  static let baseReach = 0.75

  static func axis(size: CGSize, degrees: Double, reach: Double, overlay: Bool) -> (UnitPoint, UnitPoint) {
    let width = max(Double(size.width), 1)
    let height = max(Double(size.height), 1)
    let radians = degrees * .pi / 180
    let dx = sin(radians)
    let dy = -cos(radians)
    let half = overlay ? (width * abs(dx) + height * abs(dy)) / 2 : hypot(width * dx, height * dy) * hypot(width, height) / (2 * max(width, height))
    let startX = width / 2 - half * dx
    let startY = height / 2 - half * dy
    let span = 2 * half * reach
    return (UnitPoint(x: startX / width, y: startY / height), UnitPoint(x: (startX + span * dx) / width, y: (startY + span * dy) / height))
  }
}

public enum ThemeTextures {
  public static var tile: (String) -> [UInt8]? = { _ in nil }
  static let side = 128
  static var images: [String: CGImage] = [:]

  static func image(_ texture: String) -> CGImage? {
    if let cached = images[texture] { return cached }
    guard let alpha = tile(texture), alpha.count == side * side else { return nil }
    var bytes = [UInt8](repeating: 0, count: side * side * 4)
    for index in 0..<(side * side) { bytes[index * 4 + 3] = alpha[index] }
    guard let provider = CGDataProvider(data: Data(bytes) as CFData), let space = CGColorSpace(name: CGColorSpace.sRGB),
      let image = CGImage(
        width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4, space: space,
        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: provider, decode: nil,
        shouldInterpolate: false, intent: .defaultIntent)
    else { return nil }
    images[texture] = image
    return image
  }
}

public struct ThemeDrawingView: View {
  let drawing: ThemeDrawing

  public init(drawing: ThemeDrawing) {
    self.drawing = drawing
  }

  public var body: some View {
    ZStack {
      RGBA(drawing.under).color
      GeometryReader { proxy in
        let base = ThemeDrawing.axis(size: proxy.size, degrees: drawing.angle, reach: ThemeDrawing.baseReach, overlay: false)
        let cross = ThemeDrawing.axis(size: proxy.size, degrees: drawing.angle + 45, reach: 1, overlay: true)
        ZStack {
          LinearGradient(colors: drawing.ramp.map { RGBA($0).color }, startPoint: base.0, endPoint: base.1)
          if let overlay = drawing.overlay {
            LinearGradient(colors: [RGBA(overlay, alpha: 0).color, RGBA(overlay, alpha: drawing.overlayAlpha).color], startPoint: cross.0, endPoint: cross.1)
          }
        }
      }
      .opacity(drawing.layerAlpha)
      if let texture = drawing.texture, let image = ThemeTextures.image(texture) {
        Image(decorative: image, scale: 2)
          .resizable(resizingMode: .tile)
          .interpolation(.none)
          .opacity(drawing.grainAlpha)
      }
    }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }
}
