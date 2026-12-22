#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DuoTabRail: View {
  let frame: CGRect
  @Environment(AppModel.self) private var model
  @Environment(\.spaceDirectory) private var spaces
  @Environment(\.glassClarity) private var clarity
  @Environment(\.deckTransition) private var deckTransition
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let incognito = model.selectedTab?.isPrivate ?? model.isIncognito
    let tabs = railTabs(incognito: incognito)
    let shown = TabRail.shown(tabs.map(\.id), selected: model.selectedTab?.id, capacity: TabRail.capacity(height: frame.height))
    let byID = Dictionary(tabs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    GlassEffectContainer(spacing: TabRail.pitch - TabRail.item) {
      VStack(spacing: TabRail.pitch - TabRail.item) {
        ForEach(shown, id: \.self) { id in
          if let tab = byID[id] { item(tab, incognito: incognito) }
        }
        newTab(incognito: incognito)
      }
      .frame(width: frame.width, height: frame.height, alignment: .top)
    }
    .incognitoGlassScheme(incognito)
    .position(x: frame.midX, y: frame.midY)
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    .ignoresSafeArea()
    .opacity(isCovered ? 0 : 1)
    .allowsHitTesting(!isCovered)
    .accessibilityHidden(isCovered)
    .accessibilityElement(children: .contain)
    .accessibilityLabel("Tabs")
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: shown)
    .animation(Motion.fade, value: isCovered)
  }

  private var isCovered: Bool {
    model.shell.search != nil || model.shell.surface != .browsing || (deckTransition.map { $0.phase != .idle } ?? false)
  }

  private func railTabs(incognito: Bool) -> [CoreTab] {
    if let spaces { return spaces.tabs(in: model.tabs, incognito: incognito) }
    return model.tabs.tabs.filter { $0.isPrivate == incognito }
  }

  private func glass(incognito: Bool) -> Glass {
    GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: incognito)
  }

  private func item(_ tab: CoreTab, incognito: Bool) -> some View {
    let selected = tab.id == model.selectedTab?.id
    return Button {
      guard !selected else { return }
      model.haptics.play(.selection)
      model.selectTab(id: tab.id)
    } label: {
      Group {
        if tab.isPrivate {
          IncognitoEyes(size: IncognitoEyes.Size.pill)
        } else {
          Favicon(image: nil, pageURL: tab.url, isPrivate: tab.isPrivate, size: TabRail.glyph)
        }
      }
      .frame(width: TabRail.item, height: TabRail.item)
      .contentShape(.circle)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .clarityGlass(glass(incognito: incognito), clarity: clarity, in: .circle)
    .overlay {
      Circle()
        .strokeBorder(.primary.opacity(selected ? 0.55 : 0), lineWidth: 2)
        .allowsHitTesting(false)
    }
    .accessibilityLabel(DuoTabTitle.title(tab))
    .accessibilityAddTraits(selected ? .isSelected : [])
    .contextMenu {
      Button("Close Tab", systemImage: "xmark", role: .destructive) { model.closeTab(id: tab.id) }
    }
  }

  private func newTab(incognito: Bool) -> some View {
    Button {
      model.send(.openSearch(SearchSession(anchor: nil, incognito: incognito)))
    } label: {
      Image(systemName: "plus")
        .font(.system(size: DuoMetrics.toolbarGlyph, weight: .medium))
        .frame(width: TabRail.item, height: TabRail.item)
        .contentShape(.circle)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .clarityGlass(glass(incognito: incognito), clarity: clarity, in: .circle)
    .accessibilityLabel(DuoTabTitle.newTab)
  }
}
#endif
