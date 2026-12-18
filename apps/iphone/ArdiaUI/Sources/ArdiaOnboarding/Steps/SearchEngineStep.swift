import ArdiaDesign
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

struct SearchEngineStep: View {
  let isLive: Bool

  @Environment(OnboardingController.self) private var controller
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.onboardingAccent) private var accent
  @Environment(\.glassClarity) private var clarity

  private struct EngineChoice: Identifiable {
    let id: String
    let name: String
  }

  private static let engines: [EngineChoice] = [
    EngineChoice(id: "google", name: "Google"),
    EngineChoice(id: "duckduckgo", name: "DuckDuckGo"),
    EngineChoice(id: "kagi", name: "Kagi"),
    EngineChoice(id: "brave", name: "Brave"),
    EngineChoice(id: "perplexity", name: "Perplexity"),
    EngineChoice(id: "startpage", name: "Startpage"),
  ]

  var body: some View {
    let selectedID = controller.settings.searchEngineID
    let selectedName = Self.engines.first { $0.id == selectedID }?.name ?? "Google"

    OnboardingPage(
      title: Text("Search your \(Text("way").foregroundStyle(RGBA(accent.ink).color))."),
      subtitle: nil,
      isLive: isLive
    ) {
      VStack(spacing: Spacing.medium) {
        VStack(spacing: Spacing.small) {
          Spacer(minLength: 0)
          HStack(spacing: Spacing.small) {
            engineLogo(id: selectedID, size: 22)
            Text("Search with \(selectedName)…")
              .textRole(.body)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
              .contentTransition(.opacity)
            Spacer()
            Image(systemName: "eyes")
              .textRole(.supporting)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
          }
          .padding(.horizontal, Spacing.page)
          .frame(height: 54)
          .clarityGlass(clarity.glass, clarity: clarity, in: .capsule)
          .animation(reduceMotion ? nil : Motion.snap.animation, value: selectedID)
          Spacer(minLength: 0)
        }
        .frame(maxHeight: .infinity)

        LazyVGrid(columns: [GridItem(.flexible(), spacing: Spacing.small), GridItem(.flexible(), spacing: Spacing.small)], spacing: Spacing.small) {
          ForEach(Self.engines) { engine in
            let selected = engine.id == selectedID
            let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
            Button {
              controller.settings.setSearchEngine(engine.id)
            } label: {
              HStack(spacing: Spacing.tight) {
                engineLogo(id: engine.id, size: 26)
                Text(engine.name)
                  .textRole(.body)
                  .fontWeight(selected ? .semibold : .regular)
                  .foregroundStyle(SemanticColor.text.scheme.style)
                  .lineLimit(1)
                Spacer(minLength: 0)
                if selected {
                  Image(systemName: "checkmark.circle.fill")
                    .textRole(.supporting)
                    .foregroundStyle(RGBA(accent.fill).color)
                }
              }
              .padding(.horizontal, Spacing.small)
              .frame(minHeight: 60)
              .clarityGlass(
                selected ? GlassTokens.glass(clarity: clarity, interactive: true, tint: RGBA(accent.fill, alpha: 0.22), incognito: false) : clarity.glass.interactive(),
                clarity: clarity,
                in: shape
              )
              .overlay {
                shape.strokeBorder(selected ? RGBA(accent.fill).color : .clear, lineWidth: 2)
              }
              .contentShape(shape)
            }
            .buttonStyle(.ardiaFilled)
            .accessibilityAddTraits(selected ? .isSelected : [])
          }
        }
      }
    } actions: {
      OnboardingPrimaryButton(title: "Continue", action: controller.advance)
    }
  }

  @ViewBuilder
  private func engineLogo(id: String, size: CGFloat) -> some View {
    #if canImport(UIKit)
    if let image = UIImage(named: "SearchEngine-\(id)") {
      Image(uiImage: image)
        .resizable()
        .interpolation(.high)
        .scaledToFit()
        .frame(width: size, height: size)
        .clipShape(.rect(cornerRadius: Radius.badge, style: .continuous))
    } else {
      Image(systemName: "magnifyingglass")
        .textRole(.supporting)
        .frame(width: size, height: size)
    }
    #else
    Image(systemName: "magnifyingglass")
      .textRole(.supporting)
      .frame(width: size, height: size)
    #endif
  }
}
