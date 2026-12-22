#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI
import UIKit

struct MiniPlayer: View {
  let tab: WebTab
  let media: MediaReport
  let width: CGFloat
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
    card
      .offset(x: swipe.value)
      .opacity(MiniPlayerSwipe.opacity(offset: swipe.value, width: width))
      .simultaneousGesture(swipeAway(width: width))
      .opacity(1 - fold)
      .scaleEffect(reduceMotion ? 1 : 1 - 0.18 * fold, anchor: .bottom)
      .offset(y: reduceMotion ? 0 : Self.gap * fold)
      .allowsHitTesting(fold < 0.5)
      .accessibilityHidden(fold >= 0.5)
  }

  private var card: some View {
    HStack(spacing: 0) {
      Button { unlessSwiped(goToTab) } label: {
        HStack(spacing: 0) {
          PlayerArtwork(tab: tab, size: Self.height - 2 * Spacing.tight)
            .scaleEffect(reduceMotion || isPlaying ? 1 : 0.88)
            .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: isPlaying)
          VStack(alignment: .leading, spacing: 2) {
            Text(title).textRole(.supporting).fontWeight(.semibold).lineLimit(1)
            if detail != title {
              Text(detail).textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style).lineLimit(1)
            }
          }
          .contentTransition(.opacity)
          .animation(Motion.fade, value: title)
          .dynamicTypeSize(...DynamicTypeSize.xxLarge)
          .padding(.leading, Spacing.small)
          .padding(.trailing, Spacing.tight)
          .frame(maxWidth: .infinity, alignment: .leading)
        }
        .contentShape(.rect)
      }
      .buttonStyle(.ardiaFilled)
      .accessibilityLabel(title)
      .accessibilityValue(detail == title ? "" : detail)
      .accessibilityHint(String(localized: "Goes to its tab."))
      ViewThatFits(in: .horizontal) {
        controls(back: true, forward: true)
        controls(back: false, forward: true)
        controls(back: false, forward: false)
      }
    }
    .padding(.horizontal, Spacing.tight)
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
          if reduceMotion {
            swipe.set(0)
          } else {
            swipe.animate(to: 0, velocity: velocity, token: Motion.handoff)
          }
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

  private func controls(back: Bool, forward: Bool) -> some View {
    HStack(spacing: 0) {
      if back { control(preferences.skipBackSymbol, skipBackLabel, size: 15.7) { unlessSwiped { tab.send(.skipBack) } } }
      control(isPlaying ? "pause.fill" : "play.fill", isPlaying ? String(localized: "Pause") : String(localized: "Play"), size: 18) {
        unlessSwiped { tab.send(isPlaying ? .pause : .play) }
      }
      if forward { control(preferences.skipForwardSymbol, skipForwardLabel, size: 15.7) { unlessSwiped { tab.send(.skipForward) } } }
      control("xmark", String(localized: "Close Mini Player"), size: 15, secondary: true) { unlessSwiped { tab.closeMiniPlayer() } }
    }
    .fixedSize()
  }

  private func control(_ symbol: String, _ label: String, size: CGFloat, secondary: Bool = false, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.system(size: size, weight: size > 17 ? .medium : .semibold))
        .foregroundStyle(secondary ? SemanticColor.supporting.color : SemanticColor.text.color)
        .contentTransition(reduceMotion ? .opacity : .symbolEffect(.replace))
        .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: symbol)
        .frame(width: 26, height: 26)
        .frame(width: HitTarget.minimum, height: Self.height)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .accessibilityLabel(label)
  }
}

private struct PlayerArtwork: View {
  let tab: WebTab
  let size: CGFloat

  var body: some View {
    let host = PageHost.registrable(tab.state.barHost)
    Favicon(image: nil, pageURL: "https://\(host)", isPrivate: tab.isPrivate, size: size)
      .clipShape(.circle)
      .accessibilityHidden(true)
  }
}

struct MiniPlayerBeside: View {
  let tab: WebTab
  let media: MediaReport
  @Environment(\.glassClarity) private var clarity
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let playing = media.state == .playing
    HStack(spacing: Spacing.hairline) {
      PlayerArtwork(tab: tab, size: 22)
      Button {
        tab.send(playing ? .pause : .play)
      } label: {
        Image(systemName: playing ? "pause.fill" : "play.fill")
          .fixedFont(.init(size: 14, weight: .medium))
          .dynamicTypeSize(.large)
          .contentTransition(reduceMotion ? .opacity : .symbolEffect(.replace))
          .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: playing)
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
