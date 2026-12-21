#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckHeaderRow: View {
  let deck: DeckModel
  let onIncognito: () -> Void

  private var incognito: Bool { deck.side.isIncognito }

  var body: some View {
    GlassEffectContainer(spacing: GlassTokens.deckHeaderSpacing) {
      HStack(spacing: GlassTokens.deckHeaderSpacing) {
        Color.clear
          .frame(width: 1, height: 1)
          .accessibilityElement()
          .accessibilityLabel(incognito ? DeckCopy.incognito : DeckCopy.tabs)
          .accessibilityAddTraits(.isHeader)
        Spacer(minLength: Spacing.tight)
        if deck.snapshot.syncOn {
          DeckIncognitoSwitch(deck: deck, size: HitTarget.minimum, action: onIncognito)
        }
        DeckMoreMenu(incognito: incognito)
      }
    }
    .incognitoGlassScheme(incognito)
  }
}

struct DeckMoreMenu: View {
  let incognito: Bool

  @Environment(AppModel.self) private var app

  var body: some View {
    Menu {
      Button("History", systemImage: "clock.arrow.circlepath") { app.send(.present(.library(.history))) }
      Button("Bookmarks", systemImage: "star") { app.send(.present(.library(.bookmarks))) }
      Button("Downloads", systemImage: "arrow.down.circle") { app.send(.present(.library(.downloads))) }
      Button("Settings", systemImage: "gearshape") { app.send(.present(.settings(page: nil))) }
    } label: {
      DeckGlassCircle(size: HitTarget.minimum, incognito: incognito, tint: nil) {
        Image(systemName: "ellipsis")
          .fixedFont(.init(size: 16, weight: .medium))
          .dynamicTypeSize(.large)
          .foregroundStyle(SemanticColor.text.scheme.style)
      }
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .menuIndicator(.hidden)
    .menuOrder(.fixed)
    .tint(SemanticColor.text.color)
    .roundMenuPreview()
    .accessibilityLabel("More")
  }
}

struct DeckIncognitoSwitch: View {
  let deck: DeckModel
  let size: CGFloat
  let action: () -> Void
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    let on = deck.side.isIncognito
    Button(action: action) {
      IncognitoEyes(isOpen: !on, size: 20)
        .fontWeight(.medium)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .frame(width: size, height: size)
        .contentShape(.circle)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: on), clarity: clarity, in: .circle)
    .incognitoGlassScheme(on)
    .contextMenu {
      if deck.hasIncognitoTabs {
        Button("Close Incognito Tabs", systemImage: "xmark", role: .destructive) { deck.requestCloseIncognito() }
      }
    }
    .roundMenuPreview()
    .accessibilityLabel(DeckCopy.incognito)
    .accessibilityHint(on ? "Shows your tabs." : "Shows your Incognito tabs.")
    .accessibilityAddTraits(on ? [.isToggle, .isSelected] : .isToggle)
    .accessibilityAction(named: "Close Incognito Tabs") { deck.requestCloseIncognito() }
  }
}
#endif
