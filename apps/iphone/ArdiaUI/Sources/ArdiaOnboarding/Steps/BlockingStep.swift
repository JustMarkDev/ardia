import ArdiaDesign
import ArdiaShell
import SwiftUI

struct BlockingStep: View {
  let isLive: Bool

  @Environment(AppModel.self) private var model
  @Environment(OnboardingController.self) private var controller
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.colorScheme) private var colorScheme
  @Environment(\.onboardingAccent) private var accent
  @Environment(\.haptics) private var haptics
  @State private var nudgeCount = 0

  private static let rows: [(key: OnboardingSettingKey, title: String)] = [
    (.blockingAds, "Block Ads"),
    (.blockingTrackers, "Block Trackers"),
    (.blockingCookieBanners, "Block Cookie Banners"),
  ]

  var body: some View {
    let adsBlocked = controller.binding(for: .blockingAds).wrappedValue
    let trackersBlocked = controller.binding(for: .blockingTrackers).wrappedValue
    let cookiesBlocked = controller.binding(for: .blockingCookieBanners).wrappedValue

    OnboardingPage(
      title: Text("Browse without \(Text("noise").foregroundStyle(RGBA(accent.ink).color))."),
      subtitle: nil,
      isLive: isLive
    ) {
      VStack(spacing: Spacing.medium) {
        BlockingLivePreview(
          adsBlocked: adsBlocked,
          trackersBlocked: trackersBlocked,
          cookiesBlocked: cookiesBlocked,
          look: model.spaceLook,
          dark: colorScheme == .dark,
          accent: RGBA(accent.fill).color
        )
        .frame(maxHeight: .infinity)
        .animation(reduceMotion ? nil : Motion.snap.animation, value: adsBlocked)
        .animation(reduceMotion ? nil : Motion.snap.animation, value: trackersBlocked)
        .animation(reduceMotion ? nil : Motion.snap.animation, value: cookiesBlocked)
        OnboardingCard {
          ForEach(Self.rows, id: \.key) { row in
            OnboardingToggleRow(title: row.title, isOn: binding(for: row.key))
            if row.key != Self.rows.last?.key {
              OnboardingDivider()
            }
          }
        }
        .sensoryFeedback(.warning, trigger: nudgeCount)
      }
    } actions: {
      OnboardingPrimaryButton(title: "Continue", action: controller.advance)
    }
  }

  private func binding(for key: OnboardingSettingKey) -> Binding<Bool> {
    guard key == .blockingAds || key == .blockingTrackers else {
      return controller.binding(for: key)
    }
    return Binding(
      get: {
        if !controller.binding(for: key).wrappedValue {
          controller.setSetting(key, to: true)
        }
        return true
      },
      set: { next in
        if !next {
          controller.setSetting(key, to: true)
          nudgeCount += 1
          let title = key == .blockingAds
            ? "Why are you trying to turn off ad blocking?"
            : "Why would you want to be tracked?"
          model.toasts.show(
            Toast(
              key: "onboarding-blocking-\(key.rawValue)",
              title: title,
              detail: "You can change this later in Settings.",
              systemImage: "hand.raised.fill",
              length: .long,
              outcome: .warning
            )
          )
        }
      }
    )
  }
}

private struct BlockingLivePreview: View {
  let adsBlocked: Bool
  let trackersBlocked: Bool
  let cookiesBlocked: Bool
  let look: SpaceLook
  let dark: Bool
  let accent: Color

  @Environment(\.glassClarity) private var clarity

  var body: some View {
    let page = dark ? ColorRoles.previewDarkPage.color : Color.white
    let ink = dark ? Color.white : Color.black
    let barGlass = GlassTokens.glass(clarity: clarity, interactive: false, tint: SpaceInk.glassTint(for: look, incognito: false), incognito: false)

    ZStack(alignment: .bottom) {
      VStack(alignment: .leading, spacing: Spacing.small) {
        HStack {
          Text("THE DAILY WEB")
            .textRole(.tiny)
            .fontWeight(.bold)
            .foregroundStyle(ink.opacity(0.6))
          Spacer()
          if adsBlocked && trackersBlocked && cookiesBlocked {
            Label("Clean", systemImage: "checkmark.shield.fill")
              .textRole(.tiny)
              .fontWeight(.semibold)
              .foregroundStyle(accent)
              .padding(.horizontal, Spacing.tight)
              .padding(.vertical, 3)
              .background(accent.opacity(0.16), in: .capsule)
              .transition(.opacity.combined(with: .scale(scale: 0.9)))
          } else if !trackersBlocked {
            Label("3 trackers", systemImage: "eye.fill")
              .textRole(.tiny)
              .fontWeight(.semibold)
              .foregroundStyle(SemanticColor.destructive.scheme.style)
              .padding(.horizontal, Spacing.tight)
              .padding(.vertical, 3)
              .background(SemanticColor.destructive.color.opacity(0.16), in: .capsule)
              .transition(.opacity.combined(with: .scale(scale: 0.9)))
          }
        }

        Text("Designing calmer software for everyday browsing")
          .textRole(.label)
          .fontWeight(.bold)
          .foregroundStyle(ink)
          .fixedSize(horizontal: false, vertical: true)

        RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
          .fill(
            LinearGradient(
              colors: [accent.opacity(dark ? 0.30 : 0.18), ink.opacity(0.06)],
              startPoint: .topLeading,
              endPoint: .bottomTrailing
            )
          )
          .frame(maxWidth: .infinity)
          .frame(height: adsBlocked ? 92 : 56)

        if !adsBlocked {
          VStack(alignment: .leading, spacing: Spacing.hairline) {
            HStack {
              Text("AD")
                .textRole(.tiny)
                .fontWeight(.bold)
                .foregroundStyle(ColorRoles.warningInk.style)
                .padding(.horizontal, Spacing.hairline)
                .padding(.vertical, 2)
                .background(ColorRoles.warningInk.style.opacity(0.2), in: .capsule)
              Text("Sponsored")
                .textRole(.tiny)
                .foregroundStyle(ink.opacity(0.55))
              Spacer()
              Text("Shop Now")
                .textRole(.tiny)
                .fontWeight(.semibold)
                .foregroundStyle(ink)
                .padding(.horizontal, Spacing.tight)
                .padding(.vertical, 3)
                .background(ink.opacity(0.14), in: .capsule)
            }
            Text("Limited time offer: 50% off today only!")
              .textRole(.supporting)
              .fontWeight(.medium)
              .foregroundStyle(ink.opacity(0.85))
              .lineLimit(1)
          }
          .padding(Spacing.small)
          .background(ink.opacity(0.08), in: .rect(cornerRadius: Radius.control, style: .continuous))
          .overlay {
            RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
              .strokeBorder(ColorRoles.warningInk.style.opacity(0.35), lineWidth: 1)
          }
          .transition(.opacity.combined(with: .scale(scale: 0.95)))
        }

        VStack(alignment: .leading, spacing: Spacing.tight) {
          Capsule().fill(ink.opacity(0.22)).frame(maxWidth: .infinity).frame(height: 7)
          Capsule().fill(ink.opacity(0.18)).frame(maxWidth: 250).frame(height: 7)
          Capsule().fill(ink.opacity(0.15)).frame(maxWidth: 210).frame(height: 7)
          if adsBlocked && cookiesBlocked {
            Capsule().fill(ink.opacity(0.14)).frame(maxWidth: 260).frame(height: 7)
            Capsule().fill(ink.opacity(0.12)).frame(maxWidth: 170).frame(height: 7)
          }
        }
        Spacer(minLength: 0)
      }
      .padding(Spacing.page)
      .padding(.bottom, 52)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(page)

      VStack(spacing: Spacing.tight) {
        if !cookiesBlocked {
          VStack(alignment: .leading, spacing: Spacing.tight) {
            Text("We value your privacy")
              .textRole(.supporting)
              .fontWeight(.semibold)
              .foregroundStyle(ink)
            Text("Allow cookies for personalized ads and tracking.")
              .textRole(.tiny)
              .foregroundStyle(ink.opacity(0.65))
              .lineLimit(1)
            HStack(spacing: Spacing.tight) {
              Text("Manage")
                .textRole(.tiny)
                .fontWeight(.medium)
                .foregroundStyle(ink.opacity(0.75))
                .frame(maxWidth: .infinity, minHeight: 28)
                .background(ink.opacity(0.1), in: .capsule)
              Text("Accept All")
                .textRole(.tiny)
                .fontWeight(.semibold)
                .foregroundStyle(dark ? Color.black : Color.white)
                .frame(maxWidth: .infinity, minHeight: 28)
                .background(ink, in: .capsule)
            }
          }
          .padding(Spacing.small)
          .background(dark ? ColorRoles.classicBarSurface.dark.color : Color.white, in: .rect(cornerRadius: Radius.control, style: .continuous))
          .overlay {
            RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
              .strokeBorder(ink.opacity(0.14), lineWidth: 1)
          }
          .shadow(color: OnboardingInk.cardShadow.color, radius: 10, y: 4)
          .padding(.horizontal, Spacing.small)
          .transition(.opacity.combined(with: .move(edge: .bottom)))
        }

        HStack(spacing: Spacing.tight) {
          Image(systemName: adsBlocked && trackersBlocked ? "shield.fill" : "shield")
            .textRole(.tiny)
            .foregroundStyle(adsBlocked && trackersBlocked ? accent : ink.opacity(0.6))
          Text(verbatim: "dailyweb.org")
            .textRole(.tiny)
            .fontWeight(.medium)
            .foregroundStyle(ink)
          Spacer()
          Image(systemName: "ellipsis")
            .textRole(.tiny)
            .foregroundStyle(ink.opacity(0.7))
        }
        .padding(.horizontal, Spacing.small)
        .frame(height: 36)
        .clarityGlass(barGlass, clarity: clarity, in: .capsule)
        .padding(.horizontal, Spacing.page)
      }
      .padding(.bottom, Spacing.small)
    }
    .frame(maxWidth: .infinity, minHeight: 220, maxHeight: .infinity)
    .clipShape(.rect(cornerRadius: OnboardingLayout.cardRadius, style: .continuous))
    .overlay {
      RoundedRectangle(cornerRadius: OnboardingLayout.cardRadius, style: .continuous)
        .strokeBorder(ink.opacity(0.14), lineWidth: 1)
    }
    .shadow(color: OnboardingInk.cardShadow.color, radius: 14, y: 6)
    .accessibilityHidden(true)
  }
}
