import Foundation
import SwiftUI

nonisolated public enum Typography {
  public static func style(forReferenceSize size: CGFloat) -> Font.TextStyle? {
    switch size {
    case 28: .title
    case 22: .title2
    case 20: .title3
    case 17: .body
    case 16: .callout
    case 15: .subheadline
    case 13: .footnote
    case 12: .caption
    case 11: .caption2
    default: nil
    }
  }

  public static func bodyPoints(for size: DynamicTypeSize) -> CGFloat {
    switch size {
    case .xSmall: 14
    case .small: 15
    case .medium: 16
    case .large: 17
    case .xLarge: 19
    case .xxLarge: 21
    case .xxxLarge: 23
    case .accessibility1: 28
    case .accessibility2: 33
    case .accessibility3: 40
    case .accessibility4: 47
    case .accessibility5: 53
    @unknown default: 17
    }
  }

  public static func fontScale(for size: DynamicTypeSize) -> CGFloat {
    bodyPoints(for: size) / 17
  }
}

nonisolated public enum DynamicTypeCap {
  public static let chrome: CGFloat = 1.35
  public static let settingsTile: CGFloat = 1.6
}

nonisolated public enum LargeTextThreshold {
  public static let pageMenuTitleBelowButtons: CGFloat = 1.6
  public static let hidesVoiceButton: CGFloat = 1.5
  public static let wrapsSearchRows: CGFloat = 1.5
  public static let hidesPinTitles: CGFloat = 1.5
  public static let appIconGridTwoPerRow: CGFloat = 1.2
}

nonisolated public struct FixedFont: Sendable, Equatable {
  public let size: CGFloat
  public let weight: Font.Weight
  public let relativeTo: Font.TextStyle
  public let cap: CGFloat?

  public init(size: CGFloat, weight: Font.Weight, relativeTo: Font.TextStyle = .body, cap: CGFloat? = nil) {
    self.size = size
    self.weight = weight
    self.relativeTo = relativeTo
    self.cap = cap
  }

  public static let barHost = FixedFont(size: 15, weight: .regular, cap: DynamicTypeCap.chrome)
  public static let pillHost = FixedFont(size: 13.5, weight: .medium, cap: DynamicTypeCap.chrome)
  public static let searchField = FixedFont(size: 20, weight: .medium, cap: DynamicTypeCap.chrome)
  public static let deckCardHeader = FixedFont(size: 13, weight: .semibold, relativeTo: .footnote, cap: DynamicTypeCap.chrome)

  public func scaledSize(fontScale: CGFloat) -> CGFloat {
    let scale = cap.map { min(fontScale, $0) } ?? fontScale
    return (size * max(scale, 0)).rounded(toPlaces: 2)
  }
}

nonisolated private struct FixedFontModifier: ViewModifier {
  let font: FixedFont
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  func body(content: Content) -> some View {
    let scaled = font.scaledSize(fontScale: Typography.fontScale(for: dynamicTypeSize))
    content.font(.system(size: scaled, weight: font.weight))
  }
}

nonisolated extension View {
  public func fixedFont(_ font: FixedFont) -> some View {
    modifier(FixedFontModifier(font: font))
  }
}

nonisolated extension CGFloat {
  func rounded(toPlaces places: Int) -> CGFloat {
    let factor = CGFloat(pow(10, Double(places)))
    return (self * factor).rounded() / factor
  }
}
