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

private struct FaviconRequest: Hashable {
  let pageURL: String?
  let isPrivate: Bool
}

public struct Favicon: View {
  let image: Image?
  let plate: FaviconPlate?
  let pageURL: String?
  let isPrivate: Bool
  let size: CGFloat

  @State private var fetched: CGImage?

  public init(image: Image?, plate: FaviconPlate? = nil, pageURL: String?, isPrivate: Bool, size: CGFloat) {
    self.image = image
    self.plate = plate
    self.pageURL = pageURL
    self.isPrivate = isPrivate
    self.size = size
    _fetched = State(initialValue: image == nil ? FaviconLoader.shared.cached(for: pageURL) : nil)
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
    .task(id: FaviconRequest(pageURL: pageURL, isPrivate: isPrivate)) {
      guard image == nil else { return }
      fetched = FaviconLoader.shared.cached(for: pageURL)
      if fetched == nil { fetched = await FaviconLoader.shared.load(for: pageURL, isPrivate: isPrivate) }
    }
  }

  private var resolvedImage: Image? {
    image ?? fetched.map { Image(decorative: $0, scale: 1) }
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
    Favicon(image: nil, pageURL: "https://www.github.com/ardia", isPrivate: false, size: FaviconSize.pin)
    Favicon(image: nil, pageURL: "https://apple.com", isPrivate: false, size: FaviconSize.placeholder)
    Favicon(image: nil, pageURL: nil, isPrivate: false, size: FaviconSize.placeholder)
    Favicon(image: Image(systemName: "star.fill"), plate: .light, pageURL: nil, isPrivate: false, size: FaviconSize.placeholder)
    Favicon(image: nil, pageURL: "https://example.org", isPrivate: false, size: FaviconSize.row)
  }
  .padding()
}
