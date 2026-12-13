#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckCardHeader: View {
  let tab: DeckTab
  let layout: DeckHeaderLayout
  let onClose: () -> Void

  @ScaledMetric(relativeTo: .footnote) private var titleSize: CGFloat = 13

  var body: some View {
    HStack(spacing: DeckHeaderLayout.iconSpacing) {
      Group {
        if tab.isPrivate {
          RoundedRectangle(cornerRadius: 4, style: .continuous)
            .fill(IncognitoColors.cardFill.color)
            .overlay(Image(systemName: "eyes").font(.system(size: 9, weight: .semibold)).foregroundStyle(.white.opacity(0.85)))
        } else {
          Favicon(image: nil, pageURL: tab.url, size: DeckHeaderLayout.icon)
        }
      }
      .frame(width: DeckHeaderLayout.icon, height: DeckHeaderLayout.icon)
      .opacity(layout.iconReveal)
      Text(tab.isPrivate ? DeckCopy.incognito : tab.displayTitle)
        .font(.system(size: min(titleSize, 13 * DeckHeaderLayout.maxFontScale), weight: .medium))
        .foregroundStyle(.primary)
        .lineLimit(1)
        .fixedSize()
        .frame(width: layout.titleWidth, alignment: .leading)
        .mask(TrailingFade())
        .opacity(layout.titleReveal)
      Spacer(minLength: 0)
    }
    .frame(width: layout.available, height: DeckHeaderLayout.height, alignment: .leading)
    .overlay(alignment: .trailing) {
      DeckClosePlate(action: onClose)
        .opacity(layout.closeReveal)
        .allowsHitTesting(layout.closeReveal > 0.5)
    }
    .accessibilityHidden(true)
  }
}

struct TrailingFade: View {
  var body: some View {
    HStack(spacing: 0) {
      Rectangle()
      LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
        .frame(width: DeckHeaderLayout.trailingFade)
    }
  }
}

struct DeckClosePlate: View {
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Image(systemName: "xmark")
        .font(.system(size: 10, weight: .semibold))
        .foregroundStyle(.secondary)
        .frame(width: DeckHeaderLayout.closeSize, height: DeckHeaderLayout.closeSize)
        .background(.thinMaterial, in: .circle)
        .frame(width: DeckHeaderLayout.closeHit, height: DeckHeaderLayout.closeHit)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .padding(.trailing, -(DeckHeaderLayout.closeHit - DeckHeaderLayout.closeSize) / 2)
    .accessibilityLabel("Close Tab")
  }
}
#endif
