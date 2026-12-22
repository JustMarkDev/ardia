#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

struct DuoSidebar: View {
  enum Variant {
    case overlay
    case panel
  }

  let variant: Variant
  let close: () -> Void
  @Environment(AppModel.self) private var model
  @Environment(\.spaceDirectory) private var spaces
  @Environment(\.tabCleanup) private var tabCleanup
  @Environment(\.tabGrouping) private var tabGrouping
  @Environment(\.colorScheme) private var scheme
  @Environment(\.glassClarity) private var clarity
  @State private var pins: [OmniboxPin] = []
  @State private var loadedPinsSpaceID: String?
  @State private var chosenIncognito: Bool?
  @State private var sidebar = DuoSidebarState.shared
  @State private var groupEditor: DuoGroupEditor?
  @State private var groupName = ""

  private let session = WebSession.shared

  var body: some View {
    VStack(spacing: 0) {
      header
      DuoAddressField(page: selectedPage, incognito: incognito, leading: EmptyView(), layout: .sidebar, edit: editAddress)
        .padding(.horizontal, DuoMetrics.sidebarPadding)
      ScrollView {
        VStack(alignment: .leading, spacing: 0) {
          if variant == .overlay, !incognito, !visiblePins.isEmpty {
            tiles
          }
          Text("Today")
            .textRole(.supporting).fontWeight(.medium)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .padding(.leading, DuoMetrics.sidebarHeadingLead)
            .padding(.top, DuoMetrics.sidebarHeadingTop)
            .padding(.bottom, DuoMetrics.sidebarHeadingBottom)
            .accessibilityAddTraits(.isHeader)
          let tabs = listedTabs
          let byID = Dictionary(tabs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
          let groups = tabGrouping?.tabGroups(among: tabs.map(\.id)) ?? []
          ForEach(TabGroupLayout.arranged(tabs.map(\.id), groups: groups), id: \.tabID) { slot in
            if slot.startsGroup, let group = slot.group {
              groupHeader(group)
            }
            if slot.group?.isCollapsed != true, let tab = byID[slot.tabID] {
              row(tab, group: slot.group, groups: groups)
            }
          }
          newTabRow
        }
        .padding(.horizontal, DuoMetrics.sidebarPadding)
        .padding(.bottom, DuoMetrics.sidebarPadding)
      }
      .scrollBounceBehavior(.basedOnSize)
      .scrollIndicators(.hidden)
    }
    .background {
      if variant == .overlay {
        RoundedRectangle(cornerRadius: DuoMetrics.sidebarRadius, style: .continuous)
          .fill(.background)
          .shadow(color: DuoInk.sidebarShadow(dark: scheme == .dark), radius: DuoInk.sidebarShadowRadius)
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityLabel(variant == .overlay ? "Sidebar" : "Tabs")
    .alert(groupEditor?.title ?? "", isPresented: groupEditorShown, presenting: groupEditor) { editor in
      TextField(TabGroupCopy.name, text: $groupName)
      Button(editor.confirm) { commit(editor) }
      Button(TabGroupCopy.cancel, role: .cancel) { groupEditor = nil }
    }
    .task(id: PinsLoad(spaceID: spaces?.currentSpaceID, opening: sidebar.openings)) { await loadPins() }
    .onChange(of: sidebar.openings) { resetIncognito() }
    .onChange(of: model.selectedTab?.id) { resetIncognito() }
  }

  private var visiblePins: [OmniboxPin] {
    loadedPinsSpaceID == spaces?.currentSpaceID ? pins : []
  }

  private func resetIncognito() {
    chosenIncognito = nil
    model.isIncognito = incognito
  }

  private struct PinsLoad: Hashable {
    var spaceID: String?
    var opening: Int
  }

  private var incognito: Bool {
    DuoSidebarList.incognito(chosen: chosenIncognito, selected: model.selectedTab, fallback: model.isIncognito)
  }

  private var selectedPage: PageState? {
    guard let selected = model.selectedTab, selected.hasPage else { return nil }
    return session.existingTab(selected.id)?.state
  }

  private var listedTabs: [CoreTab] {
    if let spaces { return spaces.tabs(in: model.tabs, incognito: incognito) }
    return model.tabs.tabs.filter { $0.isPrivate == incognito }
  }

  private var header: some View {
    HStack(spacing: DuoMetrics.sidebarHeaderGap) {
      spaceTitle
        .frame(maxWidth: .infinity, alignment: .leading)
      incognitoSwitch
      moreMenu
      if variant == .overlay {
        Button("Hide Sidebar", systemImage: "sidebar.left", action: close)
          .labelStyle(.iconOnly)
          .font(.system(size: DuoMetrics.sidebarGlyph, weight: .medium))
          .frame(width: DuoMetrics.hitTarget, height: DuoMetrics.hitTarget)
          .contentShape(.rect)
          .buttonStyle(.ardiaGlyphOnGlass)
      }
    }
    .frame(height: DuoMetrics.sidebarHeaderHeight)
    .padding(.leading, DuoMetrics.sidebarPadding + DuoMetrics.sidebarHeaderLead)
    .padding(.trailing, DuoMetrics.sidebarPadding)
    .padding(.top, variant == .overlay ? DuoMetrics.sidebarHeaderTop : DuoMetrics.panelTop)
  }

  @ViewBuilder
  private var spaceTitle: some View {
    if incognito {
      Label("Incognito", systemImage: "eyeglasses")
        .textRole(.label)
        .labelStyle(.titleOnly)
        .accessibilityAddTraits(.isHeader)
    } else if let spaces, let current = spaces.currentSpace, spaces.spaces.count > 1 {
      Menu {
        ForEach(spaces.spaces) { space in
          Button {
            guard space.id != current.id else { return }
            model.haptics.play(.selection)
            spaces.selectSpace(id: space.id)
          } label: {
            if space.id == current.id {
              Label(space.name, systemImage: "checkmark")
            } else {
              Text(space.name)
            }
          }
        }
      } label: {
        spaceLabel(current, chevron: true)
      }
      .menuOrder(.fixed)
      .accessibilityLabel("Space, \(current.name)")
      .accessibilityHint("Shows your Mac’s spaces.")
    } else if let current = spaces?.currentSpace {
      spaceLabel(current, chevron: false)
        .accessibilityAddTraits(.isHeader)
    } else {
      Text("Tabs")
        .textRole(.label)
        .lineLimit(1)
        .accessibilityAddTraits(.isHeader)
    }
  }

  private func spaceLabel(_ space: SpaceEntry, chevron: Bool) -> some View {
    HStack(spacing: Spacing.hairline + 2) {
      if let emoji = space.emoji {
        Text(emoji)
      } else if let symbol = space.symbol {
        Image(systemName: symbol)
      }
      Text(space.name).lineLimit(1)
      if chevron {
        Image(systemName: "chevron.down").textRole(.tiny).fontWeight(.semibold).foregroundStyle(SemanticColor.supporting.scheme.style)
      }
    }
    .textRole(.label)
    .foregroundStyle(SemanticColor.text.scheme.style)
  }

  private var incognitoSwitch: some View {
    let on = incognito
    return Button {
      model.haptics.play(.selection)
      chosenIncognito = !on
      model.isIncognito = !on
    } label: {
      IncognitoEyes(isOpen: on, size: DuoMetrics.sidebarRowIcon)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .frame(width: DuoMetrics.hitTarget, height: DuoMetrics.hitTarget)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .accessibilityLabel("Incognito")
    .accessibilityHint(on ? "Shows your tabs." : "Shows your Incognito tabs.")
    .accessibilityAddTraits(on ? [.isToggle, .isSelected] : .isToggle)
  }

  private var moreMenu: some View {
    Menu {
      Button("Spaces", systemImage: "laptopcomputer") { present(.spaces) }
      Button("History", systemImage: "clock") { present(.library(.history)) }
      Button("Bookmarks", systemImage: "book") { present(.library(.bookmarks)) }
      Button("Downloads", systemImage: "arrow.down.circle") { present(.library(.downloads)) }
      Button("Archive", systemImage: "archivebox") { present(.archive) }
      if let tabGrouping, listedTabs.count > 1 {
        Divider()
        Button(TabGroupCopy.tidyTabs, systemImage: "sparkles") { tabGrouping.tidyTabs(listedTabs.map(\.id)) }
      }
      let duplicates = incognito ? 0 : tabCleanup?.duplicateTabCount ?? 0
      if duplicates > 0, let tabCleanup {
        Divider()
        Button(TabCleanupCopy.closeDuplicates(duplicates), systemImage: "square.on.square") { tabCleanup.closeDuplicateTabs() }
      }
      Divider()
      Button("Settings", systemImage: "gearshape") { present(.settings(page: nil)) }
    } label: {
      Image(systemName: "ellipsis")
        .font(.system(size: DuoMetrics.sidebarGlyph, weight: .medium))
        .frame(width: DuoMetrics.hitTarget, height: DuoMetrics.hitTarget)
        .contentShape(.rect)
    }
    .menuOrder(.fixed)
    .accessibilityLabel("More")
  }

  private var tiles: some View {
    let shown = visiblePins
    let rows = stride(from: 0, to: shown.count, by: DuoMetrics.sidebarTilesPerRow).map {
      Array(shown[$0..<min($0 + DuoMetrics.sidebarTilesPerRow, shown.count)])
    }
    return VStack(spacing: DuoMetrics.sidebarTileGap) {
      ForEach(rows, id: \.first?.id) { row in
        HStack(spacing: DuoMetrics.sidebarTileGap) {
          ForEach(row) { pin in tile(pin) }
          if row.count < DuoMetrics.sidebarTilesPerRow {
            Color.clear.frame(maxWidth: .infinity, maxHeight: 0)
          }
        }
      }
    }
    .padding(.top, DuoMetrics.sidebarPadding)
  }

  @ViewBuilder
  private func tile(_ pin: OmniboxPin) -> some View {
    switch pin.kind {
    case .link(let url):
      Button { openPinned(PinnedLink(key: pin.id, url: url)) } label: { tileFace(pageURL: url, folder: false) }
        .buttonStyle(.ardiaGlyphOnGlass)
        .accessibilityLabel(pin.title)
    case .folder(let links):
      Menu {
        ForEach(links, id: \.url) { link in
          Button(link.title.isEmpty ? link.url : link.title) {
            openPinned(PinnedLink(key: PinnedLink.folderKey(pin: pin.id, url: link.url), url: link.url))
          }
        }
      } label: {
        tileFace(pageURL: nil, folder: true)
      }
      .accessibilityLabel(pin.title)
      .accessibilityHint("Shows the folder’s tabs.")
    }
  }

  private func tileFace(pageURL: String?, folder: Bool) -> some View {
    Group {
      if folder {
        Image(systemName: "folder.fill").font(.system(size: DuoMetrics.sidebarTileIcon)).foregroundStyle(SemanticColor.supporting.scheme.style)
      } else {
        Favicon(image: nil, pageURL: pageURL, isPrivate: incognito, size: DuoMetrics.sidebarTileIcon)
      }
    }
    .frame(maxWidth: .infinity)
    .frame(height: DuoMetrics.sidebarTileHeight)
    .contentShape(.rect)
    .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: incognito), clarity: clarity, in: .rect(cornerRadius: Radius.card, style: .continuous))
  }

  private var groupEditorShown: Binding<Bool> {
    Binding(
      get: { groupEditor != nil },
      set: { if !$0 { groupEditor = nil } }
    )
  }

  private func edit(_ editor: DuoGroupEditor) {
    groupName = editor.initialName
    groupEditor = editor
  }

  private func commit(_ editor: DuoGroupEditor) {
    groupEditor = nil
    let trimmed = groupName.trimmingCharacters(in: .whitespacesAndNewlines)
    switch editor {
    case .create(let tabID, let suggested):
      tabGrouping?.createTabGroup(name: trimmed.isEmpty ? suggested : trimmed, tabIDs: [tabID])
    case .rename(let id, _):
      guard !trimmed.isEmpty else { return }
      tabGrouping?.renameTabGroup(id: id, name: trimmed)
    }
  }

  private func groupHeader(_ group: TabGroupEntry) -> some View {
    Button {
      tabGrouping?.setTabGroupCollapsed(id: group.id, collapsed: !group.isCollapsed)
    } label: {
      HStack(spacing: DuoMetrics.sidebarRowGap) {
        Image(systemName: group.isCollapsed ? "chevron.right" : "chevron.down")
          .textRole(.tiny).fontWeight(.semibold)
          .frame(width: DuoMetrics.sidebarRowIcon)
        Text(group.name)
          .textRole(.supporting).fontWeight(.medium)
          .lineLimit(1)
          .frame(maxWidth: .infinity, alignment: .leading)
        Text(TabGroupCopy.tabCount(group.tabIDs.count))
          .textRole(.caption)
      }
      .foregroundStyle(SemanticColor.supporting.scheme.style)
      .padding(.leading, DuoMetrics.sidebarRowLead)
      .padding(.trailing, DuoMetrics.sidebarRowLead)
      .frame(height: DuoMetrics.sidebarRowPitch)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .contextMenu {
      Button(TabGroupCopy.rename, systemImage: "pencil") { edit(.rename(id: group.id, current: group.name)) }
      Button(group.isCollapsed ? TabGroupCopy.expand : TabGroupCopy.collapse, systemImage: group.isCollapsed ? "rectangle.expand.vertical" : "rectangle.compress.vertical") {
        tabGrouping?.setTabGroupCollapsed(id: group.id, collapsed: !group.isCollapsed)
      }
      Button(TabGroupCopy.ungroup, systemImage: "rectangle.stack.badge.minus") { tabGrouping?.ungroupTabGroup(id: group.id) }
    }
    .accessibilityLabel(group.name)
    .accessibilityValue(TabGroupCopy.tabCount(group.tabIDs.count))
    .accessibilityHint(group.isCollapsed ? TabGroupCopy.expand : TabGroupCopy.collapse)
    .accessibilityAddTraits(.isHeader)
  }

  @ViewBuilder
  private func groupMenu(_ tab: CoreTab, group: TabGroupEntry?, groups: [TabGroupEntry]) -> some View {
    if let tabGrouping {
      Menu {
        Button(TabGroupCopy.newGroup, systemImage: "plus") {
          edit(.create(tabID: tab.id, suggested: TabGroupCopy.suggestedName(host: DuoTabTitle.host(tab.url) ?? "")))
        }
        let others = groups.filter { $0.id != group?.id }
        if !others.isEmpty {
          Divider()
          ForEach(others) { other in
            Button(other.name) { tabGrouping.addTabs([tab.id], toGroup: other.id) }
          }
        }
      } label: {
        Label(TabGroupCopy.addToGroup, systemImage: "rectangle.stack.badge.plus")
      }
      if group != nil {
        Button(TabGroupCopy.removeFromGroup, systemImage: "rectangle.stack.badge.minus") { tabGrouping.removeTabsFromGroups([tab.id]) }
      }
      Divider()
    }
  }

  private func row(_ tab: CoreTab, group: TabGroupEntry?, groups: [TabGroupEntry]) -> some View {
    let selected = tab.id == model.selectedTab?.id
    let title = DuoTabTitle.title(tab)
    return HStack(spacing: 0) {
      Button {
        close()
        if !selected { model.selectTab(id: tab.id) } else if model.shell.surface != .browsing { model.send(.showSelectedTab(hasPage: tab.hasPage)) }
      } label: {
        HStack(spacing: DuoMetrics.sidebarRowGap) {
          Group {
            if tab.isPrivate {
              IncognitoEyes(size: DuoMetrics.sidebarRowIcon)
            } else {
              Favicon(image: nil, pageURL: tab.url, isPrivate: tab.isPrivate, size: DuoMetrics.sidebarRowIcon)
            }
          }
          .frame(width: DuoMetrics.sidebarRowIcon)
          Text(title)
            .textRole(.body)
            .foregroundStyle(SemanticColor.text.scheme.style)
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.leading, DuoMetrics.sidebarRowLead + (group == nil ? 0 : Spacing.small))
        .frame(height: DuoMetrics.sidebarRowHeight)
        .contentShape(.rect)
      }
      .buttonStyle(.ardiaRow)
      .accessibilityLabel(title)
      .accessibilityValue(tab.isPrivate ? "Incognito, \(DuoTabTitle.host(tab.url) ?? "")" : DuoTabTitle.host(tab.url) ?? "")
      .accessibilityAddTraits(selected ? .isSelected : [])
      if selected {
        Button("Close Tab", systemImage: "xmark") { model.closeTab(id: tab.id) }
          .labelStyle(.iconOnly)
          .font(.system(size: DuoMetrics.sidebarCloseGlyph, weight: .semibold))
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .frame(width: DuoMetrics.sidebarRowClose, height: DuoMetrics.sidebarRowHeight)
          .contentShape(.rect)
          .buttonStyle(.ardiaGlyphOnGlass)
      }
    }
    .background {
      if selected {
        RoundedRectangle(cornerRadius: DuoMetrics.sidebarRowRadius, style: .continuous)
          .fill(DuoInk.rowSelection(dark: scheme == .dark || incognito))
      }
    }
    .frame(height: DuoMetrics.sidebarRowPitch)
    .contextMenu {
      groupMenu(tab, group: group, groups: groups)
      Button("Close Tab", systemImage: "xmark", role: .destructive) { model.closeTab(id: tab.id) }
    }
  }

  private var newTabRow: some View {
    Button {
      close()
      model.send(.openSearch(SearchSession(anchor: nil, incognito: incognito)))
    } label: {
      HStack(spacing: DuoMetrics.sidebarRowGap) {
        Image(systemName: "plus")
          .font(.system(size: DuoMetrics.sidebarPlusGlyph, weight: .medium))
          .frame(width: DuoMetrics.sidebarRowIcon)
        Text(DuoTabTitle.newTab).textRole(.body)
      }
      .foregroundStyle(SemanticColor.supporting.scheme.style)
      .padding(.leading, DuoMetrics.sidebarRowLead)
      .frame(maxWidth: .infinity, minHeight: DuoMetrics.sidebarRowPitch, alignment: .leading)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .accessibilityLabel(DuoTabTitle.newTab)
  }

  private func editAddress() {
    close()
    guard let selected = model.selectedTab, selected.hasPage else {
      model.send(.openSearch(SearchSession(anchor: nil, incognito: incognito)))
      return
    }
    let url = session.existingTab(selected.id)?.state.url?.absoluteString ?? selected.url
    model.send(.openSearch(SearchSession(anchor: .address, query: url, incognito: selected.isPrivate)))
  }

  private func openPinned(_ link: PinnedLink) {
    close()
    guard model.openPinned(link) else {
      model.haptics.play(.error)
      return
    }
    model.haptics.play(.selection)
  }

  private func present(_ route: SheetRoute) {
    close()
    model.send(.present(route))
  }

  private func loadPins() async {
    let targetSpaceID = spaces?.currentSpaceID
    if loadedPinsSpaceID != targetSpaceID {
      pins = []
    }
    guard let omnibox = model.core.omnibox else { return }
    let idle = await DuoSidebarList.idle(from: omnibox, space: targetSpaceID, limit: DuoMetrics.sidebarPinLimit)
    guard !Task.isCancelled else { return }
    pins = idle.pins
    loadedPinsSpaceID = targetSpaceID
  }
}
private enum DuoGroupEditor: Hashable {
  case create(tabID: String, suggested: String)
  case rename(id: String, current: String)

  var title: String {
    switch self {
    case .create: TabGroupCopy.newGroupTitle
    case .rename: TabGroupCopy.renameTitle
    }
  }

  var initialName: String {
    switch self {
    case .create(_, let suggested): suggested
    case .rename(_, let current): current
    }
  }

  var confirm: String {
    switch self {
    case .create: TabGroupCopy.create
    case .rename: TabGroupCopy.save
    }
  }
}
#endif
