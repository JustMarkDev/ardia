#if canImport(UIKit)
import SwiftUI

struct SoftEdgeFade: View {
  static let lead: CGFloat = 36

  let color: Color

  var body: some View {
    LinearGradient(
      stops: [
        .init(color: color.opacity(0), location: 0),
        .init(color: color.opacity(0.7), location: 0.32),
        .init(color: color.opacity(0.95), location: 0.6),
        .init(color: color.opacity(0.97), location: 1),
      ],
      startPoint: .top,
      endPoint: .bottom
    )
  }
}
#endif
