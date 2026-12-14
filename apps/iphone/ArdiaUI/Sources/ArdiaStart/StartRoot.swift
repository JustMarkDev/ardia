import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct StartRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.haptics) private var haptics
  @Environment(\.glassClarity) private var clarity
  @Environment(\.startShelf) private var shelfSource
  @Environment(\.startPreferences) private var injectedPreferences
  @State private var dropTargeted = false
  @State private var shelf = StartShelfModel()
  @State private var localPreferences = StartPreferencesStore()
  @State private var customizing = false

  private var syncEnabled: Bool { model.isSyncEnabled() }
  private let reopenClosedTab: (() -> Void)?

  public init(reopenClosedTab: (() -> Void)? = nil) {
    self.reopenClosedTab = reopenClosedTab
  }

  private var searching: Bool { model.shell.search != nil && !model.isSearchClosing }
  private var incognito: Bool { model.isIncognito }
  private var preferences: StartPreferencesStore { injectedPreferences ?? localPreferences }
  private var wantedSections: [StartSection] { preferences.preferences.visibleSections(incognito: incognito, searching: false) }
  private var shelfKey: StartShelfKey { StartShelfKey(sections: wantedSections, revision: model.tabs.revision, sheetOpen: model.shell.sheet != nil) }
  private var contentFade: Animation { reduceMotion ? Motion.fade : Motion.contentHide.animation }

  public var body: some View {
    GeometryReader { proxy in
      let screen = CGSize(
        width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
        height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
      )
      let insets = BarInsets(screen: screen, safeBottom: proxy.safeAreaInsets.bottom)
      let sides = insets.sideInsets(safeLeading: proxy.safeAreaInsets.leading, safeTrailing: proxy.safeAreaInsets.trailing)
      let shelves = shelf.shown(wantedSections)
      ZStack(alignment: .bottom) {
        SpaceGradient(look: preferences.preferences.backdrop.look(space: model.spaceLook), incognito: incognito, dark: scheme == .dark)
        Group {
          if shelves.isEmpty {
            mark
              .frame(maxWidth: .infinity, maxHeight: .infinity)
              .padding(.bottom, insets.barTopFromBottom)
          } else {
            ScrollView(.vertical) {
              VStack(spacing: Spacing.section) {
                mark
                  .frame(maxWidth: .infinity)
                  .frame(height: StartShelfLayout.markHeight(available: screen.height - insets.barTopFromBottom - proxy.safeAreaInsets.top))
                StartShelves(
                  sections: shelves,
                  items: shelf.items,
                  sideInset: max(sides.leading - proxy.safeAreaInsets.leading, Spacing.page),
                  open: openShelfItem,
                  seeAll: { model.send(.present(.library($0.librarySection))) }
                )
              }
              .padding(.top, proxy.safeAreaInsets.top)
              .padding(.bottom, insets.barTopFromBottom + Spacing.large)
            }
            .scrollIndicators(.hidden)
            .scrollBounceBehavior(.basedOnSize)
            .transition(.opacity)
          }
        }
        .padding(.leading, proxy.safeAreaInsets.leading)
        .padding(.trailing, proxy.safeAreaInsets.trailing)
        .animation(contentFade, value: shelves)
        .opacity(searching ? 0 : 1)
        .scaleEffect(searching && !reduceMotion ? 0.96 : 1)
        .animation(contentFade, value: searching)
        .allowsHitTesting(!searching)
        .accessibilityHidden(searching)
        if !incognito {
          customizeButton
            .padding(.top, proxy.safeAreaInsets.top + Spacing.tight)
            .padding(.trailing, sides.trailing)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
            .opacity(searching ? 0 : 1)
            .animation(contentFade, value: searching)
            .allowsHitTesting(!searching)
            .accessibilityHidden(searching)
            .transition(.opacity)
        }
        StartBar(
          leading: StartLeading.choose(hasTabs: hasTabs, syncEnabled: syncEnabled),
          plusWidth: StartPlusWidth.width(span: screen.width - sides.leading - sides.trailing, control: BarInsets.control, gap: insets.gap),
          gap: insets.gap,
          incognito: incognito,
          canReopen: reopenClosedTab != nil,
          searching: searching,
          hidesPlusGlass: model.shell.search?.anchor == .startPlus,
          actions: StartBarActions(
            leading: openLeading,
            plus: { openSearch(anchor: .startPlus) },
            menu: perform,
            settings: { model.present(.settings(page: nil), from: .settings) }
          )
        )
        .padding(.leading, sides.leading)
        .padding(.trailing, sides.trailing)
        .padding(.bottom, insets.bottom)
      }
      .animation(contentFade, value: incognito)
      .ignoresSafeArea()
      .dropDestination(for: URL.self, isEnabled: !searching) { urls, _ in openDropped(urls) }
      .modifier(StartDropTargeting(isTargeted: $dropTargeted))
      .accessibilityDropPoint(.center, description: "Open Link", isEnabled: !searching)
      .onAppear { model.toastAnchor = .barTop(fromBottom: insets.barTopFromBottom) }
    }
    .ignoresSafeArea(.keyboard)
    .background {
      Button("New Tab") { openSearch(anchor: .startPlus) }
        .keyboardShortcut("l", modifiers: .command)
        .hidden()
        .accessibilityHidden(true)
    }
    .task(id: shelfKey) {
      guard !shelfKey.sheetOpen else { return }
      await shelf.load(from: shelfSource, sections: shelfKey.sections)
    }
    .sheet(isPresented: $customizing) {
      StartCustomizeSheet(store: preferences, spaceLook: model.spaceLook)
    }
  }

  private var mark: some View {
    StartAppIcon(incognito: incognito) { openSearch(anchor: nil) }
      .scaleEffect(dropTargeted && !reduceMotion ? StartDrop.targetScale : 1)
      .animation(Motion.snap.animation(reduceMotion: reduceMotion), value: dropTargeted)
  }

  private var customizeButton: some View {
    Button("Customize Start Page", systemImage: "slider.horizontal.3") { customizing = true }
      .labelStyle(.iconOnly)
      .textRole(.supporting)
      .foregroundStyle(.secondary)
      .frame(width: HitTarget.minimum, height: HitTarget.minimum)
      .contentShape(.circle)
      .buttonStyle(.ardiaGlyphOnGlass)
      .materializedGlass(!searching, clarity.glass.interactive(), in: .circle, clarity: clarity)
      .accessibilityShowsLargeContentViewer()
  }

  private func openShelfItem(_ section: StartSection, _ item: StartShelfItem) {
    guard let url = try? model.core.validateExternalUrl(item.url, source: .typed), url.kind == .web else { return }
    if section == .readingList, let shelfSource {
      Task { await shelfSource.markRead(url: item.url) }
    }
    model.openPage(url, isPrivate: incognito)
  }

  private var hasTabs: Bool {
    !model.tabs.tabs.isEmpty
  }

  private func openLeading() {
    switch StartLeading.choose(hasTabs: hasTabs, syncEnabled: syncEnabled) {
    case .tabs: model.send(.openDeck)
    case .spaces: model.present(.spaces, from: .spaces)
    case .archive: model.present(.archive, from: .spaces)
    }
  }

  private func openDropped(_ urls: [URL]) {
    dropTargeted = false
    guard let link = DroppedLink.first(urls),
      let url = try? model.core.validateExternalUrl(link.absoluteString, source: .pasted), url.kind == .web
    else { return }
    haptics?.play(.commit)
    model.openPage(url, isPrivate: incognito)
  }

  private func openSearch(anchor: SearchAnchorID?) {
    guard !searching else { return }
    model.send(.openSearch(SearchSession(anchor: anchor, incognito: incognito)))
  }

  private func perform(_ item: StartPlusMenuItem) {
    switch item {
    case .newTab:
      model.isIncognito = false
      openSearch(anchor: .startPlus)
    case .newIncognitoTab:
      model.isIncognito = true
      openSearch(anchor: .startPlus)
    case .reopenClosedTab:
      reopenClosedTab?()
    }
  }
}
