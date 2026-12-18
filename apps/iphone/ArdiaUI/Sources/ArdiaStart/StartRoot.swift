import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct StartRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.haptics) private var haptics
  @Environment(\.spaceDirectory) private var spaceDirectory
  @Environment(\.glassClarity) private var clarity
  @State private var dropTargeted = false
  @State private var autoOpenedNewTab = false

  private var syncEnabled: Bool { model.isSyncEnabled() }
  private let reopenClosedTab: (() -> Void)?

  public init(reopenClosedTab: (() -> Void)? = nil) {
    self.reopenClosedTab = reopenClosedTab
  }

  private var searching: Bool { model.shell.search != nil && !model.isSearchClosing }
  private var incognito: Bool { model.isIncognito }
  private var contentFade: Animation { reduceMotion ? Motion.fade : Motion.contentHide.animation }

  public var body: some View {
    GeometryReader { proxy in
      let screen = CGSize(
        width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
        height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
      )
      let insets = BarInsets(screen: screen, safeBottom: proxy.safeAreaInsets.bottom)
      let sides = insets.sideInsets(safeLeading: proxy.safeAreaInsets.leading, safeTrailing: proxy.safeAreaInsets.trailing)
      ZStack(alignment: .bottom) {
        backdrop
        mark
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .padding(.bottom, insets.barTopFromBottom)
          .padding(.leading, proxy.safeAreaInsets.leading)
          .padding(.trailing, proxy.safeAreaInsets.trailing)
          .opacity(searching ? 0 : 1)
          .scaleEffect(searching && !reduceMotion ? 0.96 : 1)
          .animation(contentFade, value: searching)
          .allowsHitTesting(!searching)
          .accessibilityHidden(searching)
        VStack(spacing: Spacing.small) {
          if !searching, availableSpaces.count > 1 {
            startSpaceDots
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
            spaces: availableSpaces,
            currentSpaceID: spaceDirectory?.currentSpace?.id ?? availableSpaces.first?.id,
            actions: StartBarActions(
              leading: openLeading,
              plus: { openSearch(anchor: .startPlus) },
              menu: perform,
              settings: { model.present(.settings(page: nil), from: .settings) },
              selectSpace: { id in
                haptics?.play(.selection)
                spaceDirectory?.selectSpace(id: id)
              }
            )
          )
        }
        .padding(.leading, sides.leading)
        .padding(.trailing, sides.trailing)
        .padding(.bottom, insets.bottom)
      }
      .animation(contentFade, value: incognito)
      .ignoresSafeArea()
      .dropDestination(for: URL.self, isEnabled: !searching) { urls, _ in openDropped(urls) }
      .modifier(StartDropTargeting(isTargeted: $dropTargeted))
      .accessibilityDropPoint(.center, description: "Open Link", isEnabled: !searching)
      .onAppear {
        model.toastAnchor = .barTop(fromBottom: insets.barTopFromBottom)
        maybeAutoOpenNewTab()
      }
      .onChange(of: hasTabs) { _, nowHasTabs in
        if nowHasTabs {
          autoOpenedNewTab = false
        } else {
          maybeAutoOpenNewTab()
        }
      }
    }
    .ignoresSafeArea(.keyboard)
    .background {
      Button("New Tab") { openSearch(anchor: .startPlus) }
        .keyboardShortcut("l", modifiers: .command)
        .hidden()
        .accessibilityHidden(true)
    }
  }

  private var availableSpaces: [SpaceEntry] {
    guard syncEnabled, !incognito, let spaces = spaceDirectory?.spaces, spaces.count > 1 else { return [] }
    return spaces
  }

  private var spaceBinding: Binding<String> {
    Binding(
      get: { spaceDirectory?.currentSpace?.id ?? availableSpaces.first?.id ?? "" },
      set: { id in
        guard id != spaceDirectory?.currentSpace?.id else { return }
        haptics?.play(.selection)
        spaceDirectory?.selectSpace(id: id)
      }
    )
  }

  @ViewBuilder
  private var backdrop: some View {
    let spaces = availableSpaces
    if spaces.count > 1 {
      #if os(iOS)
      TabView(selection: spaceBinding) {
        ForEach(spaces) { space in
          SpaceGradient(look: space.look, incognito: false, dark: scheme == .dark)
            .ignoresSafeArea()
            .tag(space.id)
        }
      }
      .tabViewStyle(.page(indexDisplayMode: .never))
      .ignoresSafeArea()
      .allowsHitTesting(!searching)
      .accessibilityHidden(searching)
      #else
      SpaceGradient(look: model.spaceLook, incognito: incognito, dark: scheme == .dark)
      #endif
    } else {
      SpaceGradient(look: model.spaceLook, incognito: incognito, dark: scheme == .dark)
    }
  }

  private var startSpaceDots: some View {
    let spaces = availableSpaces
    let currentID = spaceDirectory?.currentSpace?.id ?? spaces.first?.id
    return Menu {
      ForEach(spaces) { space in
        let selected = space.id == currentID
        Button {
          haptics?.play(.selection)
          spaceDirectory?.selectSpace(id: space.id)
        } label: {
          Label(space.name, systemImage: selected ? "checkmark" : (space.symbol ?? "square.stack"))
        }
      }
    } label: {
      HStack(spacing: Spacing.tight) {
        ForEach(spaces) { space in
          let active = space.id == currentID
          Circle()
            .fill(RGBA(space.look.swatch).color)
            .frame(width: active ? 8 : 7, height: active ? 8 : 7)
            .opacity(active ? 1 : 0.45)
        }
      }
      .padding(.horizontal, Spacing.small)
      .frame(minHeight: 28)
      .contentShape(.capsule)
    }
    .menuOrder(.fixed)
    .accessibilityLabel(String(localized: "Switch Space"))
  }

  private func maybeAutoOpenNewTab() {
    guard !autoOpenedNewTab,
      !hasTabs,
      model.shell.surface == .start,
      model.shell.search == nil,
      !model.shell.isPresenting,
      !model.shell.isOnboarding
    else { return }
    autoOpenedNewTab = true
    openSearch(anchor: .startPlus)
  }

  private var mark: some View {
    StartAppIcon(incognito: incognito, previewName: model.appIconPreviewName) { openSearch(anchor: nil) }
      .scaleEffect(dropTargeted && !reduceMotion ? StartDrop.targetScale : 1)
      .animation(Motion.snap.animation(reduceMotion: reduceMotion), value: dropTargeted)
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
