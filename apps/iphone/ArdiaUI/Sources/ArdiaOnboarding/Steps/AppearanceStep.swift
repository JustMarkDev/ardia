import ArdiaDesign
import ArdiaShell
import SwiftUI

struct AppearanceStep: View {
  let isLive: Bool

  @Environment(AppModel.self) private var model
  @Environment(OnboardingController.self) private var controller
  @Environment(\.colorScheme) private var colorScheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.onboardingAccent) private var accent
  @Environment(\.glassClarity) private var clarity

  private static let presets: [SpacePreset] = [.plum, .blue, .purple, .pink, .red, .orange, .green, .neutral]
  private static let modes: [(id: String, title: String)] = [
    ("system", "System"),
    ("light", "Light"),
    ("dark", "Dark"),
  ]

  var body: some View {
    let selected = controller.settings.selectedPreset
    let glass = controller.settings.prefersGlass
    let mode = controller.settings.appearanceScheme
    let look = SpaceLook(preset: selected)
    let previewDark = mode == "dark" ? true : mode == "light" ? false : colorScheme == .dark

    OnboardingPage(
      title: Text("Make it \(Text("yours").foregroundStyle(RGBA(accent.ink).color))."),
      subtitle: nil,
      isLive: isLive
    ) {
      VStack(spacing: Spacing.medium) {
        AppearancePhonePreview(look: look, glass: glass, dark: previewDark)
          .frame(maxHeight: .infinity)
          .animation(reduceMotion ? nil : Motion.snap.animation, value: selected)
          .animation(reduceMotion ? nil : Motion.snap.animation, value: glass)
          .animation(reduceMotion ? nil : Motion.snap.animation, value: previewDark)
        OnboardingCard {
          VStack(spacing: Spacing.small) {
            HStack(spacing: 0) {
              ForEach(Self.presets, id: \.self) { preset in
                let isSelected = preset == selected
                Button {
                  controller.settings.setPreset(preset)
                  model.chosenLook = SpaceLook(preset: preset)
                } label: {
                  Circle()
                    .fill(RGBA(preset.swatch).color)
                    .frame(width: 24, height: 24)
                    .padding(Spacing.scale[1])
                    .overlay {
                      if isSelected {
                        Circle().strokeBorder(RGBA(preset.swatch).color, lineWidth: 2)
                      }
                    }
                    .frame(maxWidth: .infinity, minHeight: HitTarget.minimum)
                    .contentShape(.rect)
                }
                .buttonStyle(.ardiaFilled)
                .accessibilityLabel(Text(preset.name))
                .accessibilityAddTraits(isSelected ? .isSelected : [])
              }
            }
            .padding(.horizontal, Spacing.small)
            OnboardingDivider()
            HStack(spacing: Spacing.tight) {
              stylePill(title: "Liquid Glass", selected: glass) {
                controller.settings.setPrefersGlass(true)
              }
              stylePill(title: "Classic", selected: !glass) {
                controller.settings.setPrefersGlass(false)
              }
            }
            .padding(.horizontal, Spacing.small)
            HStack(spacing: Spacing.tight) {
              ForEach(Self.modes, id: \.id) { item in
                stylePill(title: item.title, selected: mode == item.id) {
                  controller.settings.setAppearanceScheme(item.id)
                  var transaction = Transaction()
                  transaction.disablesAnimations = true
                  withTransaction(transaction) {
                    model.preferredDark = item.id == "dark" ? true : item.id == "light" ? false : nil
                  }
                }
              }
            }
            .padding(.horizontal, Spacing.small)
          }
          .padding(.vertical, Spacing.small)
        }
      }
    } actions: {
      OnboardingPrimaryButton(title: "Continue", action: controller.advance)
    }
  }

  private func stylePill(title: String, selected: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Text(title)
        .textRole(.supporting)
        .fontWeight(selected ? .semibold : .regular)
        .foregroundStyle(selected ? RGBA(accent.onFill).color : SemanticColor.text.color)
        .frame(maxWidth: .infinity, minHeight: 36)
        .background(selected ? RGBA(accent.fill).color : SemanticColor.rest.color.opacity(0.6), in: .capsule)
        .contentShape(.capsule)
    }
    .buttonStyle(.ardiaFilled)
    .accessibilityAddTraits(selected ? .isSelected : [])
  }
}

private struct AppearancePhonePreview: View {
  let look: SpaceLook
  let glass: Bool
  let dark: Bool

  @Environment(\.glassClarity) private var clarity

  var body: some View {
    let page = dark ? ColorRoles.previewDarkPage.color : Color.white
    let ink = dark ? Color.white : Color.black
    let swatch = RGBA(look.swatch).color
    let barGlass = GlassTokens.glass(clarity: clarity, interactive: false, tint: SpaceInk.glassTint(for: look, incognito: false), incognito: false)

    ZStack(alignment: .bottom) {
      VStack(alignment: .leading, spacing: Spacing.small) {
        HStack(spacing: Spacing.tight) {
          Favicon(image: nil, pageURL: "https://ardia.dev", isPrivate: false, size: 20)
          Text(verbatim: "Ardia")
            .textRole(.label)
            .foregroundStyle(ink)
          Spacer()
          Capsule().fill(swatch.opacity(0.25)).frame(width: 56, height: 18)
        }
        RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
          .fill(
            LinearGradient(
              colors: [swatch.opacity(dark ? 0.35 : 0.20), swatch.opacity(dark ? 0.10 : 0.05)],
              startPoint: .topLeading,
              endPoint: .bottomTrailing
            )
          )
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .overlay(alignment: .bottomLeading) {
            VStack(alignment: .leading, spacing: Spacing.hairline) {
              Text("The calm, fast browser.")
                .textRole(.label)
                .foregroundStyle(ink)
              Capsule().fill(ink.opacity(0.25)).frame(width: 140, height: 6)
            }
            .padding(Spacing.page)
          }
        Capsule().fill(ink.opacity(0.16)).frame(maxWidth: .infinity).frame(height: 7)
        Capsule().fill(ink.opacity(0.12)).frame(maxWidth: 200).frame(height: 7)
      }
      .padding(Spacing.page)
      .padding(.bottom, 62)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(page)

      GlassEffectContainer(spacing: GlassTokens.barMergeSpacing) {
        HStack(spacing: Spacing.small) {
          barSurface(Circle(), barGlass: barGlass) {
            Image(systemName: "chevron.left")
              .textRole(.supporting)
              .fontWeight(.medium)
              .foregroundStyle(ink)
              .frame(width: 40, height: 40)
          }
          barSurface(Capsule(), barGlass: barGlass) {
            HStack(spacing: Spacing.tight) {
              Favicon(image: nil, pageURL: "https://ardia.dev", isPrivate: false, size: 16)
              Text(verbatim: "ardia.dev")
                .textRole(.supporting)
                .fontWeight(.medium)
                .foregroundStyle(ink)
              Spacer()
              Image(systemName: "ellipsis")
                .textRole(.caption)
                .foregroundStyle(ink.opacity(0.75))
            }
            .padding(.horizontal, Spacing.small)
            .frame(height: 40)
          }
          barSurface(Circle(), barGlass: barGlass) {
            Image(systemName: "plus")
              .textRole(.supporting)
              .fontWeight(.medium)
              .foregroundStyle(ink)
              .frame(width: 40, height: 40)
          }
        }
      }
      .padding(.horizontal, Spacing.small)
      .padding(.bottom, Spacing.small)
    }
    .environment(\.colorScheme, dark ? .dark : .light)
    .frame(maxWidth: .infinity, minHeight: 200, maxHeight: .infinity)
    .clipShape(.rect(cornerRadius: OnboardingLayout.cardRadius, style: .continuous))
    .overlay {
      RoundedRectangle(cornerRadius: OnboardingLayout.cardRadius, style: .continuous)
        .strokeBorder(ink.opacity(0.14), lineWidth: 1)
    }
    .shadow(color: OnboardingInk.cardShadow.color, radius: 14, y: 6)
    .accessibilityHidden(true)
  }

  @ViewBuilder
  private func barSurface<S: Shape, Content: View>(_ shape: S, barGlass: Glass, @ViewBuilder content: () -> Content) -> some View {
    if glass {
      content()
        .clarityGlass(barGlass, clarity: clarity, in: shape)
    } else {
      content()
        .background(ColorRoles.classicBarSurface.resolved(for: dark ? .dark : .light).color, in: shape)
    }
  }
}
