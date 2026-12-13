import SwiftUI

public struct WidgetBackdrop: View {
  public var color: String?

  public init(color: String?) {
    self.color = color
  }

  public var body: some View {
    let swatch = SpaceSwatch.color(for: color)
    LinearGradient(
      colors: [swatch.mix(with: .white, by: 0.25), swatch, swatch.mix(with: .black, by: 0.25)],
      startPoint: .topLeading,
      endPoint: .bottomTrailing
    )
  }
}
