#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckHeaderRow: View {
  let deck: DeckModel
  let onIncognito: () -> Void

  @Environment(AppModel.self) private var app

  private var incognito: Bool { deck.side.isIncognito }

  var body: some View {
    GlassEffectContainer(spacing: GlassTokens.deckHeaderSpacing) {
      HStack(spacing: GlassTokens.deckHeaderSpacing) {
        DeckSpaceSwitcher(deck: deck)
        Spacer(minLength: Spacing.tight)
        if deck.snapshot.syncOn {
          DeckIncognitoSwitch(deck: deck, size: HitTarget.minimum, action: onIncognito)
        }
        DeckMoreMenu(deck: deck, syncOn: deck.snapshot.syncOn, incognito: incognito)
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
        .font(.body.weight(.semibold))
        .foregroundStyle(.primary)
        .accessibilityAddTraits(.isHeader)
        .padding(.horizontal, Spacing.hairline)
    } else if spaces.count == 1 || deck.side.isIncognito {
      Label {
        Text(deck.side.isIncognito ? DeckCopy.incognito : spaces[0].name)
      } icon: {
        if !deck.side.isIncognito { DeckSpaceGlyph(space: spaces[0]) }
      }
      .font(.body)
      .labelStyle(.titleOnly)
      .padding(.leading, 14)
      .padding(.trailing, Spacing.page)
      .frame(height: HitTarget.minimum)
      .clarityGlass(clarity.glass, clarity: clarity, in: .capsule)
      .accessibilityAddTraits(.isHeader)
    } else {
      Menu {
        Picker("Space", selection: spaceBinding) {
          ForEach(spaces) { space in
            Label(space.name, systemImage: space.symbol ?? "square.stack").tag(space.id)
          }
        }
      } label: {
        HStack(spacing: 6) {
          Text(deck.snapshot.currentSpace?.name ?? "")
            .font(.body)
            .foregroundStyle(.primary)
          Image(systemName: "chevron.down")
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(.secondary)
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
  let deck: DeckModel
  let syncOn: Bool
  let incognito: Bool

  @Environment(AppModel.self) private var app
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var showing = false
  @State private var pending: ShellEvent?
  @State private var pendingEditor: DeckGroupEditor?
  @Environment(\.dynamicTypeSize) private var typeSize
  @ScaledMetric(relativeTo: .body) private var maxMenuWidth: CGFloat = 240

  var body: some View {
    Button {
      showing = true
    } label: {
      DeckGlassCircle(size: HitTarget.minimum, incognito: incognito, tint: nil) {
        Image(systemName: "ellipsis")
          .font(.system(size: 16, weight: .medium))
          .foregroundStyle(.primary)
      }
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .accessibilityLabel("More")
    .popover(isPresented: $showing) {
      ViewThatFits(in: .vertical) {
        menuContent.fixedSize(horizontal: false, vertical: true)
        ScrollView { menuContent }
          .scrollBounceBehavior(.basedOnSize)
      }
      .frame(maxHeight: 480)
      .fixedSize(horizontal: !typeSize.isAccessibilitySize, vertical: false)
      .tint(.primary)
      .presentationCompactAdaptation(.popover)
      .onDisappear(perform: flushPending)
    }
  }

  private var menuContent: some View {
    VStack(spacing: 0) {
      DeckMenuRow(title: "Stack", systemImage: "square.stack", checked: deck.layout == .stack) { choose(.stack) }
      DeckMenuRow(title: "Grid", systemImage: "square.grid.2x2", checked: deck.layout == .grid) { choose(.grid) }
      Divider()
      if deck.sideTabCount > 1 {
        DeckMenuRow(title: LocalizedStringKey(TabGroupCopy.tidyTabs), systemImage: "sparkles") { tidy() }
          .accessibilityHint(TabGroupCopy.tidyHint)
      }
      ForEach(deck.groups) { group in
        DeckGroupMenuRow(
          group: group,
          onToggle: { toggle(group) },
          onRename: { rename(group) },
          onUngroup: { ungroup(group) }
        )
      }
      if deck.sideTabCount > 1 || !deck.groups.isEmpty {
        Divider()
      }
      if syncOn {
        DeckMenuRow(title: "Spaces", systemImage: "laptopcomputer.and.iphone") { open(.present(.spaces)) }
      }
      DeckMenuRow(title: "History", systemImage: "clock.arrow.circlepath") { open(.present(.library(.history))) }
      DeckMenuRow(title: "Bookmarks", systemImage: "star") { open(.present(.library(.bookmarks))) }
      DeckMenuRow(title: "Downloads", systemImage: "arrow.down.circle") { open(.present(.library(.downloads))) }
      DeckMenuRow(title: "Settings", systemImage: "gearshape") { open(.present(.settings(page: nil))) }
    }
    .padding(.vertical, Spacing.hairline)
    .frame(maxWidth: maxMenuWidth)
  }

  private func choose(_ mode: DeckLayoutMode) {
    showing = false
    withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck.layout = mode }
  }

  private func open(_ intent: ShellEvent) {
    pending = intent
    showing = false
  }

  private func tidy() {
    showing = false
    withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck.tidy() }
  }

  private func toggle(_ group: TabGroupEntry) {
    withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck.toggleCollapsed(group) }
  }

  private func ungroup(_ group: TabGroupEntry) {
    withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck.ungroupTabGroup(id: group.id) }
  }

  private func rename(_ group: TabGroupEntry) {
    pendingEditor = .rename(id: group.id, current: group.name)
    showing = false
  }

  private func flushPending() {
    if let editor = pendingEditor {
      pendingEditor = nil
      deck.groupEditor = editor
    }
    guard let intent = pending else { return }
    pending = nil
    app.send(intent)
  }
}

struct DeckMenuRow: View {
  let title: LocalizedStringKey
  let systemImage: String
  var checked: Bool?
  let action: () -> Void

  @ScaledMetric(relativeTo: .body) private var glyph: CGFloat = 24

  var body: some View {
    Button(action: action) {
      HStack(spacing: Spacing.small) {
        Image(systemName: systemImage)
          .frame(width: glyph)
          .accessibilityHidden(true)
        Text(title)
          .frame(maxWidth: .infinity, alignment: .leading)
        if checked != nil {
          Image(systemName: "checkmark")
            .fontWeight(.semibold)
            .frame(width: glyph)
            .opacity(checked == true ? 1 : 0)
            .accessibilityHidden(true)
        }
      }
      .font(.body)
      .foregroundStyle(.primary)
      .padding(.horizontal, Spacing.page)
      .frame(minHeight: HitTarget.minimum)
    }
    .buttonStyle(.ardiaRow)
    .accessibilityAddTraits(checked == true ? .isSelected : [])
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
        .foregroundStyle(.primary)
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
