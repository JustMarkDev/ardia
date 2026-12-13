import ArdiaDesign
import SwiftUI

extension EnvironmentValues {
  @Entry public var searchGlassClarity: Double = 0.5
}

extension Material {
  static func searchBackdrop(clarity: Double) -> Material {
    if clarity < 0.25 { return .regularMaterial }
    if clarity > 0.75 { return .ultraThinMaterial }
    return .thinMaterial
  }
}

nonisolated enum BackdropTiming {
  static let duration = 0.3
  static let overhang: CGFloat = 480
}

struct SearchBackdrop: View {
  @Environment(\.searchGlassClarity) private var clarity
  let shown: Bool
  let incognito: Bool
  let reduceMotion: Bool

  var body: some View {
    Rectangle()
      .fill(Material.searchBackdrop(clarity: clarity))
      .padding(.bottom, -BackdropTiming.overhang)
      .opacity(shown ? 1 : 0)
      .animation(reduceMotion ? Motion.fade : .easeOut(duration: BackdropTiming.duration), value: shown)
      .incognitoGlassScheme(incognito)
      .allowsHitTesting(false)
  }
}
