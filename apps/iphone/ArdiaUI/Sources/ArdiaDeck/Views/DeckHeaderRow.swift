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
        DeckSpaceSwitcher(deck: deck)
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

struct DeckSpaceSwitcher: View {
  let deck: DeckModel

  @Environment(\.colorScheme) private var scheme
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    let spaces = deck.snapshot.spaces
    if !deck.snapshot.syncOn || spaces.isEmpty {
      Text(deck.side.isIncognito ? DeckCopy.incognito : DeckCopy.tabs)
        .textRole(.label)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .accessibilityAddTraits(.isHeader)
        .padding(.horizontal, Spacing.hairline)
    } else if spaces.count == 1 || deck.side.isIncognito {
      Label {
        Text(deck.side.isIncognito ? DeckCopy.incognito : spaces[0].name)
      } icon: {
        if !deck.side.isIncognito { DeckSpaceGlyph(space: spaces[0]) }
      }
      .textRole(.body)
      .labelStyle(.titleOnly)
      .padding(.leading, 14)
      .padding(.trailing, Spacing.page)
      .frame(height: HitTarget.minimum)
      .clarityGlass(clarity.glass, clarity: clarity, in: .capsule)
      .accessibilityAddTraits(.isHeader)
    } else {
      Menu {
        ForEach(spaces) { space in
          let selected = space.id == deck.snapshot.currentSpace?.id
          Button {
            deck.selectSpace(space)
          } label: {
            Label(space.name, systemImage: selected ? "checkmark" : (space.symbol ?? "square.stack"))
          }
        }
      } label: {
        HStack(spacing: 6) {
          if let current = deck.snapshot.currentSpace, current.emoji != nil || current.symbol != nil {
            DeckSpaceGlyph(space: current)
              .textRole(.supporting)
              .foregroundStyle(SemanticColor.icon.scheme.style)
          }
          Text(deck.snapshot.currentSpace?.name ?? "")
            .textRole(.body)
            .foregroundStyle(SemanticColor.text.scheme.style)
          Image(systemName: "chevron.down")
            .font(.system(size: TextRole.tiny.referenceSize, weight: .semibold))
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        .padding(.leading, 14)
        .padding(.trailing, Spacing.page)
        .frame(height: HitTarget.minimum)
        .contentShape(.capsule)
        .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .capsule)
      }
      .menuOrder(.fixed)
      .accessibilityLabel("Space, " + (deck.snapshot.currentSpace?.name ?? ""))
      .accessibilityHint("Shows your Mac’s spaces.")
    }
  }

  private var spaceBinding: Binding<String> {
    Binding(
      get: { deck.snapshot.currentSpace?.id ?? "" },
      set: { id in
        if let space = deck.snapshot.spaces.first(where: { $0.id == id }) { deck.selectSpace(space) }
      }
    )
  }
}

struct DeckSpaceGlyph: View {
  let space: DeckSpace

  var body: some View {
    if let emoji = space.emoji {
      Text(emoji)
    } else {
      Image(systemName: space.symbol ?? "square.stack")
    }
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
