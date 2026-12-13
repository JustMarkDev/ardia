import ArdiaDesign
import SwiftUI

struct HeroTile: View {
  let systemImage: String

  @Environment(\.onboardingAccent) private var accent

  var body: some View {
    Image(systemName: systemImage)
      .font(.system(size: OnboardingLayout.heroGlyph))
      .foregroundStyle(RGBA(accent.glyph).color)
      .frame(width: OnboardingLayout.heroTile, height: OnboardingLayout.heroTile)
      .background(accent.wash.color, in: .rect(cornerRadius: OnboardingLayout.heroRadius, style: .continuous))
      .accessibilityHidden(true)
  }
}
