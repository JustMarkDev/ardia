#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct DownloadIndicator: View {
  enum Size {
    case bar
    case pill

    var ring: CGFloat { self == .bar ? 22 : 16 }
    var stroke: CGFloat { self == .bar ? 2 : 1.6 }
    var slot: CGFloat { self == .bar ? 30 : 22 }
  }

  let downloads: DownloadCenter
  let size: Size
  let accent: Color
  var visible = true
  let open: () -> Void

  @State private var clock = ProcessInfo.processInfo.systemUptime
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let state = downloads.indicator(at: clock)
    ZStack {
      if state != .none {
        Button(action: open) {
          face(state)
            .frame(width: size.slot, height: size.slot)
            .contentShape(.rect.inset(by: -7))
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .symbolBounce(on: downloads.lastFinishedAt)
        .accessibilityLabel(String(localized: "Downloads"))
        .accessibilityValue(DownloadIndicatorRules.value(for: state, running: downloads.running.count))
        .accessibilityAddTraits(state.isRunning ? .updatesFrequently : [])
        .accessibilityHint(String(localized: "Opens Downloads."))
        .transition(.opacity.animation(Motion.fade))
      }
    }
    .task(id: TickKey(state: state, items: downloads.items.count, lastFinished: downloads.lastFinishedAt)) {
      clock = ProcessInfo.processInfo.systemUptime
      guard let next = downloads.nextIndicatorChange(at: clock) else { return }
      try? await Task.sleep(for: .seconds(max(next - clock, 0.02)))
      clock = ProcessInfo.processInfo.systemUptime
    }
  }

  @ViewBuilder
  private func face(_ state: DownloadIndicatorState) -> some View {
    switch state {
    case .ring(let progress):
      ZStack {
        Circle().stroke(.primary.opacity(0.25), lineWidth: size.stroke)
        Image(systemName: "arrow.down")
          .font(.system(size: size.ring * 0.44, weight: .bold))
        if let progress {
          Circle()
            .trim(from: 0, to: progress)
            .stroke(accent, style: StrokeStyle(lineWidth: size.stroke, lineCap: .round))
            .rotationEffect(.degrees(-90))
            .animation(Motion.layout.animation, value: progress)
        } else {
          SpinningArc(color: accent, lineWidth: size.stroke, spins: visible && !reduceMotion)
        }
      }
      .frame(width: size.ring, height: size.ring)
    case .done:
      Image(systemName: "checkmark.circle.fill")
        .font(.system(size: size.ring, weight: .semibold))
        .symbolRenderingMode(.palette)
        .foregroundStyle(.white, accent)
        .frame(width: size.ring, height: size.ring)
        .transition(.symbolEffect(.drawOn).combined(with: .opacity).animation(Motion.fade))
    case .warning:
      Image(systemName: "exclamationmark")
        .symbolEffect(.wiggle, value: state)
        .font(.system(size: size.ring * 0.55, weight: .bold))
        .foregroundStyle(RGBA(RGB(hex: 0x1C1C1E)).color)
        .frame(width: size.ring * 0.75, height: size.ring * 0.75)
        .background(SchemeColor(light: RGBA(hex: 0xF5B335), dark: RGBA(hex: 0xFFB224)).style, in: .rect(cornerRadius: size.ring * 0.75 * 4.5 / 16))
    case .none:
      EmptyView()
    }
  }
}

extension DownloadIndicatorState {
  fileprivate var isRunning: Bool {
    if case .ring = self { return true }
    return false
  }
}

private struct TickKey: Hashable {
  let state: DownloadIndicatorState
  let items: Int
  let lastFinished: TimeInterval?
}

private struct SpinningArc: View {
  let color: Color
  let lineWidth: CGFloat
  let spins: Bool

  var body: some View {
    TimelineView(.animation(paused: !spins)) { context in
      let turn = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1)
      Circle()
        .trim(from: 0, to: 0.25)
        .stroke(color, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
        .rotationEffect(.degrees(spins ? turn * 360 : 0))
    }
  }
}
#endif
