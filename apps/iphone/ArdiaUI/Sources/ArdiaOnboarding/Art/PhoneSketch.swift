import ArdiaDesign
import SwiftUI

struct PhoneSketch: View {
  let isConnected: Bool

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  private static let connectedFill = Monogram.tileGradient(SpacePreset.plum.swatch).map { RGBA($0).color }

  var body: some View {
    let screenRadius = Radius.concentric(outer: SyncSketch.phoneRadius, inset: SyncSketch.phoneScreenInset)
    let swap: AnyTransition = reduceMotion ? .opacity : .scale(scale: 0).combined(with: .opacity)
    ZStack {
      RoundedRectangle(cornerRadius: SyncSketch.phoneRadius, style: .continuous)
        .fill(SyncSketch.phoneBody.color)
      Group {
        if isConnected {
          LinearGradient(colors: Self.connectedFill, startPoint: .topLeading, endPoint: .bottomTrailing)
        } else {
          SyncSketch.phoneScreen.color
        }
      }
      .clipShape(.rect(cornerRadius: screenRadius, style: .continuous))
      .padding(SyncSketch.phoneScreenInset)
      if isConnected {
        Image(systemName: "checkmark")
          .font(.system(size: SyncSketch.check, weight: .semibold))
          .foregroundStyle(.white)
          .transition(swap)
      } else {
        ZStack {
          FinderCorners(arm: SyncSketch.finder * SyncSketch.finderArmShare)
            .stroke(.white, style: StrokeStyle(lineWidth: SyncSketch.finderStroke, lineCap: .round))
          SketchQR(side: SyncSketch.finderQr, color: .white)
            .opacity(SyncSketch.finderQrOpacity)
        }
        .frame(width: SyncSketch.finder, height: SyncSketch.finder)
        .transition(swap)
      }
      Capsule()
        .fill(.black)
        .frame(width: SyncSketch.notchWidth, height: SyncSketch.notchHeight)
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.top, SyncSketch.notchTop)
    }
    .frame(width: SyncSketch.phoneWidth, height: SyncSketch.phoneHeight)
    .compositingGroup()
    .shadow(color: SyncSketch.phoneShadow.color, radius: 14, y: 8)
    .animation(reduceMotion ? OnboardingMotion.stepReduced.animation : OnboardingMotion.sketchSwap.animation, value: isConnected)
  }
}
