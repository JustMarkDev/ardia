#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

nonisolated enum ElementZapBarCopy {
  static func prompt(hasSelection: Bool) -> String {
    hasSelection ? String(localized: "Widen or narrow, then hide") : String(localized: "Tap an item to hide")
  }

  static func hiddenCount(_ count: Int) -> String? {
    count > 0 ? String(localized: "\(count) hidden") : nil
  }
}

struct ElementZapBar: View {
  let tab: WebTab
  let maxWidth: CGFloat

  @Environment(\.glassClarity) private var clarity
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  static let widest: CGFloat = 520

  var body: some View {
    let zap = tab.state.zap ?? ElementZapSession()
    VStack(spacing: Spacing.tight) {
      HStack(spacing: Spacing.tight) {
        Text(ElementZapBarCopy.prompt(hasSelection: zap.canHide))
          .textRole(.supporting)
          .foregroundStyle(.secondary)
          .lineLimit(1)
          .contentTransition(.opacity)
          .frame(maxWidth: .infinity, alignment: .leading)
        if let count = ElementZapBarCopy.hiddenCount(tab.state.hiddenCount) {
          Text(count)
            .textRole(.supporting)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .contentTransition(.numericText())
        }
      }
      .padding(.horizontal, Spacing.hairline)
      .accessibilityElement(children: .combine)
      HStack(spacing: Spacing.hairline) {
        glyph("arrow.down.right.and.arrow.up.left", String(localized: "Narrower"), enabled: zap.canNarrow) { tab.narrowElementZap() }
        glyph("arrow.up.left.and.arrow.down.right", String(localized: "Wider"), enabled: zap.canWiden) { tab.widenElementZap() }
        glyph("arrow.uturn.backward", String(localized: "Undo"), enabled: zap.canUndo) { animate { tab.undoElementZap() } }
        Button(String(localized: "Hide"), systemImage: "eye.slash") { animate { tab.hideElementZap() } }
          .buttonStyle(.ardia(.destructive, fullWidth: true))
          .disabled(!zap.canHide)
        Button(String(localized: "Done")) { tab.finishElementZap() }
          .buttonStyle(.ardia(.secondary))
      }
    }
    .padding(Spacing.tight)
    .frame(maxWidth: min(maxWidth, Self.widest))
    .clarityGlass(
      GlassTokens.glass(clarity: clarity, interactive: false, tint: nil, incognito: tab.isPrivate), clarity: clarity,
      in: RoundedRectangle(cornerRadius: Radius.panel, style: .continuous)
    )
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: zap)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: tab.state.hiddenCount)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(String(localized: "Hide Distracting Items"))
    .accessibilityAction(.escape) { tab.finishElementZap() }
  }

  private func animate(_ change: () -> Void) {
    withAnimation(Motion.layout.animation(reduceMotion: reduceMotion), change)
  }

  private func glyph(_ symbol: String, _ label: String, enabled: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .textRole(.label)
        .foregroundStyle(enabled ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .disabled(!enabled)
    .accessibilityLabel(label)
  }
}

struct ElementZapLayer: View {
  let tab: WebTab
  let geometry: BarGeometry

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    ZStack(alignment: .bottom) {
      if tab.state.isZapping {
        ElementZapBar(tab: tab, maxWidth: geometry.row.width)
          .padding(.bottom, max(geometry.screen.height - geometry.row.maxY, 0))
          .transition(.opacity.combined(with: .offset(y: Spacing.medium)))
      }
    }
    .frame(width: geometry.screen.width, height: geometry.screen.height, alignment: .bottom)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: tab.state.isZapping)
  }
}
#endif
