#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct FloatingVideo: View {
  let tab: WebTab
  let available: CGSize
  let goToTab: () -> Void

  var body: some View {
    let width = min(256, max(0, available.width - 2 * Spacing.small), available.height * 0.9)
    let height = width * 9 / 16
    let x = width / 2 + Spacing.small
    let y = height / 2 + Spacing.small
    let bounds = CGRect(x: x, y: y, width: max(0, available.width - 2 * x), height: max(0, available.height - 2 * y))
    let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
    let playing = tab.state.media?.state == .playing
    ZStack {
      WebPictureInPicture(tab: tab)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
      HStack {
        control("xmark", String(localized: "Close Video")) {
          tab.send(.pause)
          tab.stopFloatingVideo()
        }
        Spacer()
        control("pip.exit", String(localized: "Return to Tab"), action: goToTab)
      }
      .frame(maxHeight: .infinity, alignment: .top)
      if tab.state.videoCropUnavailable {
        Button(String(localized: "Return to Video"), action: goToTab)
          .buttonStyle(.ardiaFilled)
          .foregroundStyle(.white)
      } else {
        control(playing ? "pause.fill" : "play.fill", playing ? String(localized: "Pause") : String(localized: "Play")) {
          tab.send(playing ? .pause : .play)
        }
      }
    }
    .frame(width: width, height: height)
    .clipShape(shape)
    .background {
      shape.fill(.black).shadow(radius: Spacing.tight, y: Spacing.hairline)
    }
    .contentShape(.rect)
    .modifier(VideoPlacement(bounds: bounds))
  }

  private func control(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .textRole(.label)
        .foregroundStyle(.white)
        .frame(width: 32, height: 32)
        .background(.ultraThinMaterial, in: .circle)
        .environment(\.colorScheme, .dark)
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .accessibilityLabel(label)
  }
}

private struct VideoPlacement: ViewModifier {
  let bounds: CGRect

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @GestureState private var dragging = false
  @State private var previousTranslation = CGSize.zero
  @State private var origin: CGPoint?
  @State private var travel = CGSize.zero
  @State private var glide = SpringAnimator()

  func body(content: Content) -> some View {
    content
      .gesture(DragGesture(minimumDistance: 4, coordinateSpace: .global)
        .updating($dragging) { _, dragging, _ in dragging = true }
        .onChanged { move($0.translation) }
        .onEnded { value in
          move(value.translation)
          previousTranslation = .zero
          if !reduceMotion { release(velocity: value.velocity) }
        })
      .position(center)
      .onChange(of: dragging) { _, active in
        if !active { previousTranslation = .zero }
      }
      .onChange(of: reduceMotion) { _, reduced in
        if reduced { glide.stop() }
      }
      .onDisappear { glide.stop() }
  }

  private var center: CGPoint {
    let start = origin ?? CGPoint(x: bounds.maxX, y: bounds.minY)
    return clamped(CGPoint(x: start.x + travel.width * glide.value, y: start.y + travel.height * glide.value))
  }

  private func move(_ translation: CGSize) {
    let current = center
    if glide.isAnimating || glide.value != 0 { glide.set(0) }
    let next = clamped(CGPoint(
      x: current.x + (translation.width - previousTranslation.width),
      y: current.y + (translation.height - previousTranslation.height)
    ))
    if origin != next { origin = next }
    previousTranslation = translation
  }

  private func release(velocity: CGSize) {
    let frequency = Motion.handoff.angularFrequency
    let start = center
    let projected = CGPoint(x: start.x + velocity.width / frequency, y: start.y + velocity.height / frequency)
    let snapX = projected.x < bounds.midX ? bounds.minX : bounds.maxX
    let snapY = projected.y < bounds.midY ? bounds.minY : bounds.maxY
    let end = clamped(CGPoint(x: snapX, y: snapY))
    guard abs(end.x - start.x) >= 1 || abs(end.y - start.y) >= 1 else { return }
    travel = CGSize(width: end.x - start.x, height: end.y - start.y)
    glide.animate(to: 1, velocity: frequency, token: Motion.handoff)
  }

  private func clamped(_ point: CGPoint) -> CGPoint {
    CGPoint(x: min(bounds.maxX, max(bounds.minX, point.x)), y: min(bounds.maxY, max(bounds.minY, point.y)))
  }
}
#endif
