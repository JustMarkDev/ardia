import ArdiaDesign
import SwiftUI

struct LinkBubble: View {
  @Environment(\.onboardingAccent) private var accent

  private static let strip = Monogram.tileGradient(SpacePreset.plum.swatch).map { RGBA($0).color }

  var body: some View {
    HStack(alignment: .bottom, spacing: Spacing.small) {
      VStack(spacing: 0) {
        LinearGradient(colors: Self.strip, startPoint: .topLeading, endPoint: .bottomTrailing)
          .frame(height: LinkBubbleLayout.stripHeight)
        VStack(alignment: .leading, spacing: 2) {
          Text("The best tapas in Lisbon")
            .font(.subheadline.bold())
            .lineLimit(1)
          Text("timeout.com")
            .font(.caption)
            .foregroundStyle(.secondary)
            .lineLimit(1)
        }
        .padding(.horizontal, Spacing.small)
        .padding(.vertical, LinkBubbleLayout.wordsVertical)
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      .frame(width: LinkBubbleLayout.cardWidth)
      .background(OnboardingInk.groupFill.style)
      .clipShape(.rect(cornerRadius: OnboardingLayout.cardRadius, style: .continuous))
      .compositingGroup()
      .shadow(color: OnboardingInk.cardShadow.color, radius: 10, y: 3)
      Image(systemName: "arrow.right")
        .font(.system(size: LinkBubbleLayout.arrowGlyph))
        .foregroundStyle(RGBA(accent.ink).color)
        .padding(.bottom, LinkBubbleLayout.arrowLift)
      AppIconImage(side: LinkBubbleLayout.appIcon)
        .shadow(color: OnboardingInk.appIconShadow.color, radius: 10, y: 4)
        .padding(.bottom, Spacing.tight)
    }
    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    .accessibilityHidden(true)
  }
}
