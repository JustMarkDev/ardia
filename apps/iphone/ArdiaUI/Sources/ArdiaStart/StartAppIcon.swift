import ArdiaDesign
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

nonisolated enum StartIconMetrics {
  static let side: CGFloat = 128
  static let corner: CGFloat = 128 * 0.225
  static let fill = ColorRoles.appIconFill.color
}

struct StartAppIcon: View {
  let incognito: Bool
  let previewName: String
  let open: () -> Void

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var offset = CGSize.zero
  @State private var lifted = false
  @State private var slop: CGSize?
  @GestureState private var touching = false

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: StartIconMetrics.corner, style: .continuous)
    Group {
      if incognito {
        IncognitoEyes(isOpen: false, size: StartIconMetrics.side * 0.82)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .frame(width: StartIconMetrics.side, height: StartIconMetrics.side)
      } else {
        artwork
          .frame(width: StartIconMetrics.side, height: StartIconMetrics.side)
          .background(StartIconMetrics.fill, in: shape)
          .clipShape(shape)
          .shadow(color: .black.opacity(0.14), radius: 10, y: 4)
      }
    }
    .scaleEffect(touching && !lifted && !reduceMotion ? 0.94 : 1)
    .scaleEffect(lifted && !reduceMotion ? StartIconToy.liftScale : 1)
    .rotationEffect(.degrees(reduceMotion ? 0 : StartIconToy.tilt(for: offset)))
    .offset(offset)
    .contentShape(shape)
    .gesture(drag)
    .onChange(of: touching) { _, touching in
      if !touching, slop != nil { release(translation: .zero, velocity: .zero) }
    }
    .accessibilityElement()
    .accessibilityLabel(incognito ? "New Incognito Tab" : "New Tab")
    .accessibilityAddTraits(.isButton)
    .accessibilityAction { open() }
  }

  @ViewBuilder
  private var artwork: some View {
    #if canImport(UIKit)
    if let image = UIImage(named: previewName) ?? UIImage(named: "StartAppIcon") {
      Image(uiImage: image).resizable().interpolation(.high).scaledToFill()
    } else {
      StartIconMetrics.fill
    }
    #else
    StartIconMetrics.fill
    #endif
  }

  private var drag: some Gesture {
    DragGesture(minimumDistance: 0)
      .updating($touching) { _, state, _ in state = true }
      .onChanged { value in
        if slop == nil, hypot(value.translation.width, value.translation.height) >= StartIconToy.minimumDrag {
          slop = value.translation
          if !reduceMotion { withAnimation(Motion.snap.animation) { lifted = true } }
        }
        guard let slop else { return }
        offset = StartIconToy.offset(for: value.translation - slop)
      }
      .onEnded { value in
        guard let slop else {
          open()
          return
        }
        release(translation: value.translation - slop, velocity: value.velocity)
      }
  }

  private func release(translation: CGSize, velocity: CGSize) {
    slop = nil
    let toy = reduceMotion ? Motion.fade : StartIconToy.release.animation(
      initialVelocity: StartIconToy.returnVelocity(offset: offset, translation: translation, velocity: velocity)
    )
    withAnimation(toy) {
      offset = .zero
      lifted = false
    }
  }
}

extension CGSize {
  fileprivate static func - (lhs: CGSize, rhs: CGSize) -> CGSize {
    CGSize(width: lhs.width - rhs.width, height: lhs.height - rhs.height)
  }
}
