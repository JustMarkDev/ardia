#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct MiniPlayer: View {
  let tab: WebTab
  let media: MediaReport
  let geometry: BarGeometry
  let fold: Double
  let goToTab: () -> Void

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.haptics) private var haptics
  @Environment(\.glassClarity) private var clarity
  @Environment(\.mediaPreferences) private var preferences
  @State private var swipe = SpringAnimator(0, scale: 100)
  @State private var swipeBase: Double?
  @State private var threshold = HapticThreshold()
  @State private var swipedAt: TimeInterval?

  static let height: CGFloat = 56
  static let gap: CGFloat = 10
  static let maxWidth: CGFloat = 480

  private var isPlaying: Bool { media.state == .playing }
  private var title: String { media.title.isEmpty ? tab.state.barHost : media.title }
  private var detail: String { media.artist.isEmpty ? tab.state.barHost : media.artist }

  var body: some View {
    let width = min(geometry.row.width, Self.maxWidth)
    ZStack {
      card(width: width)
        .offset(x: swipe.value)
        .opacity(MiniPlayerSwipe.opacity(offset: swipe.value, width: width))
        .simultaneousGesture(swipeAway(width: width))
        .opacity(1 - fold)
        .scaleEffect(reduceMotion ? 1 : 1 - 0.12 * fold)
        .offset(y: reduceMotion ? 0 : 58 * fold)
        .position(x: geometry.row.midX, y: geometry.row.minY - Self.gap - Self.height / 2)
        .allowsHitTesting(fold < 0.5)
        .accessibilityHidden(fold >= 0.5)
    }
  }

  private func card(width: CGFloat) -> some View {
    HStack(spacing: 0) {
      Button { unlessSwiped(goToTab) } label: {
        HStack(spacing: 0) {
          artwork
          VStack(alignment: .leading, spacing: 1) {
            Text(title).font(.subheadline.weight(.semibold)).lineLimit(1)
            Text(detail).font(.footnote).foregroundStyle(.secondary).lineLimit(1)
          }
          .dynamicTypeSize(...DynamicTypeSize.xxLarge)
          .padding(.leading, 10)
          .padding(.trailing, Spacing.hairline)
          .frame(maxWidth: .infinity, alignment: .leading)
        }
        .contentShape(.rect)
      }
      .buttonStyle(.ardiaFilled)
      .accessibilityLabel(title)
      .accessibilityValue(detail == title ? "" : detail)
      .accessibilityHint(String(localized: "Goes to its tab."))
      ViewThatFits(in: .horizontal) {
        controls(back: true, forward: true, pip: media.isVideo)
        controls(back: false, forward: true, pip: media.isVideo)
        controls(back: false, forward: false, pip: media.isVideo)
        controls(back: false, forward: false, pip: false)
      }
    }
    .padding(.leading, Spacing.tight)
    .padding(.trailing, 6)
    .frame(width: width, height: Self.height)
    .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: tab.isPrivate), clarity: clarity, in: .capsule)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(String(localized: "Now Playing"))
    .accessibilityAction(.magicTap) { tab.send(isPlaying ? .pause : .play) }
    .accessibilityAction(named: skipBackLabel) { tab.send(.skipBack) }
    .accessibilityAction(named: skipForwardLabel) { tab.send(.skipForward) }
  }

  private func swipeAway(width: CGFloat) -> some Gesture {
    DragGesture(minimumDistance: 12)
      .onChanged { value in
        if swipeBase == nil {
          guard abs(value.translation.width) > abs(value.translation.height) else { return }
          swipeBase = swipe.stop()
          swipedAt = .infinity
          haptics?.begin(&threshold)
        }
        let moved = (swipeBase ?? 0) + value.translation.width
        swipe.set(moved)
        haptics?.track(&threshold, armed: MiniPlayerSwipe.dismisses(offset: moved, velocity: 0, width: width))
      }
      .onEnded { value in
        guard swipeBase != nil else { return }
        swipeBase = nil
        swipedAt = ProcessInfo.processInfo.systemUptime
        let offset = swipe.value
        let velocity = value.velocity.width
        let commits = MiniPlayerSwipe.dismisses(offset: offset, velocity: velocity, width: width)
        haptics?.end(&threshold, committed: commits)
        guard commits else {
          swipe.animate(to: 0, velocity: velocity, token: Motion.handoff)
          return
        }
        let exit = MiniPlayerSwipe.exit(offset: offset, velocity: velocity, width: width)
        if reduceMotion {
          tab.closeMiniPlayer()
          swipe.set(0)
        } else {
          swipe.animate(to: exit, velocity: velocity, token: Motion.handoff) {
            tab.closeMiniPlayer()
            swipe.set(0)
          }
        }
      }
  }

  private func unlessSwiped(_ action: () -> Void) {
    guard MiniPlayerSwipe.allowsTap(swipedAt: swipedAt, now: ProcessInfo.processInfo.systemUptime) else { return }
    action()
  }

  private var skipBackLabel: String { String(localized: "Back \(Int(preferences.skipSeconds)) seconds") }
  private var skipForwardLabel: String { String(localized: "Forward \(Int(preferences.skipSeconds)) seconds") }

  private var artwork: some View {
    Favicon(image: nil, pageURL: tab.state.url?.absoluteString, size: 40)
    .clipShape(UnevenRoundedRectangle(topLeadingRadius: 20, bottomLeadingRadius: 20, bottomTrailingRadius: 10, topTrailingRadius: 10, style: .continuous))
    .accessibilityHidden(true)
  }

  private func controls(back: Bool, forward: Bool, pip: Bool) -> some View {
    HStack(spacing: 0) {
      if back { control(preferences.skipBackSymbol, skipBackLabel, size: 15.7) { unlessSwiped { tab.send(.skipBack) } } }
      control(isPlaying ? "pause.fill" : "play.fill", isPlaying ? String(localized: "Pause") : String(localized: "Play"), size: 18) {
        unlessSwiped { tab.send(isPlaying ? .pause : .play) }
      }
      if forward { control(preferences.skipForwardSymbol, skipForwardLabel, size: 15.7) { unlessSwiped { tab.send(.skipForward) } } }
      if pip {
        control(
          media.inPictureInPicture ? "pip.exit" : "pip.enter",
          media.inPictureInPicture ? String(localized: "Exit Picture in Picture") : String(localized: "Picture in Picture"),
          size: 15.7
        ) { unlessSwiped { tab.send(.pictureInPicture) } }
      }
      control("xmark", String(localized: "Close Mini Player"), size: 15, secondary: true) { unlessSwiped { tab.closeMiniPlayer() } }
    }
    .fixedSize()
  }

  private func control(_ symbol: String, _ label: String, size: CGFloat, secondary: Bool = false, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.system(size: size, weight: size > 17 ? .medium : .semibold))
        .foregroundStyle(secondary ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
        .contentTransition(.symbolEffect(.replace))
        .animation(Motion.layout.animation, value: symbol)
        .frame(width: 26, height: 26)
        .frame(width: 44, height: Self.height)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .accessibilityLabel(label)
  }
}

struct MiniPlayerBeside: View {
  let tab: WebTab
  let media: MediaReport
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    let playing = media.state == .playing
    HStack(spacing: Spacing.hairline) {
      Favicon(image: nil, pageURL: tab.state.url?.absoluteString, size: 22)
        .clipShape(.rect(cornerRadius: Radius.badge))
      Button {
        tab.send(playing ? .pause : .play)
      } label: {
        Image(systemName: playing ? "pause.fill" : "play.fill")
          .font(.system(size: 14, weight: .medium))
          .contentTransition(.symbolEffect(.replace))
          .animation(Motion.layout.animation, value: playing)
          .frame(width: 30, height: 30)
          .contentShape(.rect.inset(by: (30 - HitTarget.minimum) / 2))
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(playing ? String(localized: "Pause") : String(localized: "Play"))
    }
    .padding(.leading, 6)
    .frame(width: BarGeometry.besideWidth, height: BarGeometry.pillHeight)
    .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: false, tint: nil, incognito: tab.isPrivate), clarity: clarity, in: .capsule)
  }
}
#endif
