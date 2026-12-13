#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckBackdrop: View {
  let look: SpaceLook
  let incognito: Bool

  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

  var body: some View {
    ZStack {
      if incognito {
        LinearGradient(
          colors: [IncognitoColors.deckBackdropTop.color, IncognitoColors.deckBackdropBottom.color],
          startPoint: .top,
          endPoint: .bottom
        )
      } else {
        DeckLookBackdrop(look: look, dark: scheme == .dark, plain: reduceTransparency)
      }
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }
}

struct DeckLookBackdrop: View {
  let look: SpaceLook
  let dark: Bool
  let plain: Bool

  var body: some View {
    let palette = DeckBackdropPalette(look: look, dark: dark)
    ZStack {
      MeshGradient(
        width: 3,
        height: 2,
        points: [[0, 0], [0.5, 0], [1, 0], [0, 1], [0.5, 1], [1, 1]],
        colors: palette.base.map { RGBA($0).color }
      )
      if !plain {
        GeometryReader { proxy in
          let size = proxy.size
          ZStack {
            ForEach(Array(palette.blobs.enumerated()), id: \.offset) { index, blob in
              let spot = DeckBackdropPalette.spots[index % DeckBackdropPalette.spots.count]
              RadialGradient(
                colors: [RGBA(blob, alpha: dark ? 0.7 : 0.85).color, RGBA(blob, alpha: 0).color],
                center: .center,
                startRadius: 0,
                endRadius: max(size.width, size.height) * spot.radius
              )
              .frame(width: size.width * 2, height: size.height * 2)
              .position(x: size.width * spot.x, y: size.height * spot.y)
            }
          }
        }
        .blendMode(dark ? .plusLighter : .normal)
        .opacity(dark ? 0.5 : 0.55)
      }
      if dark {
        LinearGradient(
          colors: [Color.black.opacity(0.5), Color.black.opacity(0.3), Color.black.opacity(0.42)],
          startPoint: .top,
          endPoint: .bottom
        )
      }
    }
    .drawingGroup()
  }
}

nonisolated struct DeckBackdropPalette: Hashable, Sendable {
  struct Spot: Hashable, Sendable {
    let x: CGFloat
    let y: CGFloat
    let radius: CGFloat
  }

  static let spots = [
    Spot(x: 0.18, y: 0.22, radius: 0.42),
    Spot(x: 0.86, y: 0.5, radius: 0.38),
    Spot(x: 0.3, y: 0.86, radius: 0.4),
  ]

  let base: [RGB]
  let blobs: [RGB]

  init(look: SpaceLook, dark: Bool) {
    let window = SpaceInk.windowTintStops(for: look, dark: dark)
    base = [0, 0.5, 1, 0.9, 0.35, 0.65].map { window.0.mixed(with: window.1, amount: $0).snapped }
    let hue = HSL(look.swatch).hue
    let grey = look.isNeutral
    func toned(_ shift: Double, _ saturation: Double, _ lightness: Double) -> RGB {
      var shifted = (hue + shift).truncatingRemainder(dividingBy: 1)
      if shifted < 0 { shifted += 1 }
      return HSL(hue: shifted, saturation: grey ? 0.04 : saturation, lightness: lightness).rgb.snapped
    }
    blobs = dark
      ? [toned(0, 0.38, 0.32), toned(0.05, 0.32, 0.27), toned(-0.06, 0.42, 0.26)]
      : [toned(0, 0.66, 0.86), toned(0.05, 0.84, 0.9), toned(-0.06, 0.7, 0.88)]
  }
}
#endif
