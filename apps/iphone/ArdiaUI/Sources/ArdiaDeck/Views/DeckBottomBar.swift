#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckBottomBar: View {
  let deck: DeckModel
  let gap: CGFloat
  let onIncognito: () -> Void
  let onNewTab: (Bool) -> Void

  @Environment(AppModel.self) private var app
  @Environment(\.searchMorphNamespace) private var morph

  private var incognito: Bool { deck.side.isIncognito }

  var body: some View {
    GlassEffectContainer(spacing: GlassTokens.barMergeSpacing) {
      HStack(spacing: gap) {
        if deck.snapshot.syncOn {
          Button {
            app.present(.spaces, from: .spaces)
          } label: {
            DeckGlassCircle(size: BarInsets.control, incognito: incognito, tint: nil) {
              Image(systemName: "laptopcomputer")
                .fixedFont(.init(size: 18, weight: .medium))
                .dynamicTypeSize(.large)
                .foregroundStyle(.primary)
                .frame(width: BarInsets.control, height: BarInsets.control)
                .presentationSource(.spaces)
            }
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .accessibilityLabel("Spaces")
          .accessibilityHint("Shows your Mac’s spaces.")
        } else {
          DeckIncognitoSwitch(deck: deck, size: BarInsets.control, action: onIncognito)
        }
        DeckSearchField(deck: deck)
        DeckPlusButton(deck: deck, onNewTab: onNewTab)
      }
    }
    .incognitoGlassScheme(incognito)
  }
}

struct DeckSearchField: View {
  let deck: DeckModel

  @State private var text = ""
  @FocusState private var focused: Bool
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    HStack(spacing: Spacing.tight) {
      Image(systemName: "magnifyingglass")
        .fixedFont(.init(size: 14, weight: .medium))
        .dynamicTypeSize(.large)
        .foregroundStyle(.primary)
        .accessibilityHidden(true)
      TextField(DeckCopy.searchTabs, text: $text)
        .font(.callout)
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .submitLabel(.search)
        .focused($focused)
        .onSubmit { focused = false }
      if !text.isEmpty {
        Button {
          text = ""
        } label: {
          Image(systemName: "xmark.circle.fill")
            .foregroundStyle(.primary)
            .frame(width: HitTarget.minimum, height: HitTarget.minimum)
            .contentShape(.rect)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .accessibilityLabel("Clear Text")
      }
    }
    .padding(.leading, Spacing.page)
    .padding(.trailing, text.isEmpty ? Spacing.page : 2)
    .frame(maxWidth: .infinity, minHeight: BarInsets.control, maxHeight: BarInsets.control)
    .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .capsule)
    .onChange(of: text) { _, query in deck.setQuery(query) }
    .onChange(of: deck.side) { _, _ in text = "" }
  }
}

struct DeckPlusButton: View {
  let deck: DeckModel
  let onNewTab: (Bool) -> Void

  @Environment(AppModel.self) private var app
  @Environment(\.searchMorphNamespace) private var morph
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.glassClarity) private var clarity

  private var incognito: Bool { deck.side.isIncognito }

  var body: some View {
    Button {
      onNewTab(incognito)
    } label: {
      Image(systemName: "plus")
        .fixedFont(.init(size: 18, weight: .medium))
        .dynamicTypeSize(.large)
        .foregroundStyle(.primary)
        .handedOff(app.shell.search?.anchor == .deckPlus)
        .frame(width: BarInsets.control, height: BarInsets.control)
        .contentShape(.circle)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .materializedGlass(
      true,
      GlassTokens.glass(clarity: clarity, interactive: true, tint: SpaceInk.glassTint(for: app.spaceLook, incognito: incognito), incognito: incognito),
      in: .circle,
      handedOff: app.shell.search?.anchor == .deckPlus,
      clarity: clarity
    )
    .modifier(MorphID(id: SearchAnchorID.deckPlus.rawValue, namespace: morph))
    .searchAnchor(.deckPlus, shape: .circle, glyph: .symbol("plus"), tint: SpaceInk.glassTint(for: app.spaceLook, incognito: incognito))
    .contextMenu { menu }
    .roundMenuPreview()
    .accessibilityLabel("New Tab")
    .confirmationDialog(
      deck.confirmation?.title ?? "",
      isPresented: confirmationShown,
      titleVisibility: .visible,
      presenting: deck.confirmation
    ) { confirmation in
      Button(confirmation.button, role: .destructive) {
        withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck.confirm(confirmation) }
      }
      Button("Cancel", role: .cancel) {}
    } message: { confirmation in
      if let message = confirmation.message { Text(message) }
    }
  }

  private var confirmationShown: Binding<Bool> {
    Binding(
      get: { deck.confirmation != nil },
      set: { if !$0 { deck.confirmation = nil } }
    )
  }

  @ViewBuilder
  private var menu: some View {
    let animation = Motion.layout.animation(reduceMotion: reduceMotion)
    if incognito {
      Button("New Tab", systemImage: "plus") { onNewTab(false) }
      Button("New Incognito Tab", systemImage: "eyes") { onNewTab(true) }
    } else {
      Button("New Incognito Tab", systemImage: "eyes") { onNewTab(true) }
    }
    if deck.snapshot.canReopen {
      Button("Reopen Last Closed Tab", systemImage: "arrow.uturn.backward") { deck.undoClose(refocus: nil) }
    }
    if !incognito, !deck.recentlyClosed.isEmpty {
      Menu {
        ForEach(deck.recentlyClosed) { tab in
          Button {
            withAnimation(animation) { deck.reopenClosed(tab) }
          } label: {
            Text(tab.displayTitle)
            if !tab.host.isEmpty, tab.host != tab.displayTitle { Text(tab.host) }
          }
          .accessibilityHint("Reopens this tab.")
        }
      } label: {
        Label("Recently Closed Tabs", systemImage: "clock.arrow.circlepath")
      }
    }
    Divider()
    if deck.sideTabCount > 1 {
      Button(TabGroupCopy.tidyTabs, systemImage: "sparkles") {
        withAnimation(animation) { deck.tidy() }
      }
      .accessibilityHint(TabGroupCopy.tidyHint)
    }
    ForEach(deck.groups) { group in
      DeckGroupMenuRow(
        group: group,
        onToggle: { withAnimation(animation) { deck.toggleCollapsed(group) } },
        onRename: { deck.requestRename(group) },
        onUngroup: { withAnimation(animation) { deck.ungroupTabGroup(id: group.id) } }
      )
    }
    if !incognito, deck.duplicateCount > 0 {
      Button(TabCleanupCopy.closeDuplicates(deck.duplicateCount), systemImage: "square.on.square") {
        withAnimation(animation) { deck.closeDuplicates() }
      }
    }
    if incognito {
      if deck.hasIncognitoTabs {
        Button("Close Incognito Tabs", systemImage: "xmark", role: .destructive) { deck.requestCloseIncognito() }
      }
    } else if !deck.snapshot.tabs.isEmpty {
      Button("Close All Tabs", systemImage: "xmark", role: .destructive) { deck.requestCloseAll() }
    }
  }
}

struct MorphID: ViewModifier {
  let id: String
  let namespace: Namespace.ID?

  func body(content: Content) -> some View {
    if let namespace {
      content.glassEffectID(id, in: namespace)
    } else {
      content
    }
  }
}
#endif
