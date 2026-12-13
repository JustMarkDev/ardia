import SwiftUI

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

public enum FaviconSize {
  public static let bar: CGFloat = 16
  public static let pill: CGFloat = 13
  public static let row: CGFloat = 20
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

  public init(image: Image?, plate: FaviconPlate? = nil, pageURL: String?, size: CGFloat) {
    self.image = image
    self.plate = plate
    self.pageURL = pageURL
    self.size = size
  }

  public var body: some View {
    let shape = RoundedRectangle(cornerRadius: size * FaviconSize.cornerShare, style: .continuous)
    Group {
      if let image {
        image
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
  }
}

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
