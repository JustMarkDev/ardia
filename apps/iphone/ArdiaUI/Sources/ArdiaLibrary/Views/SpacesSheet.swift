#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SpacesSheet: View {
  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @Environment(\.spaceDirectory) private var spaceDirectory
  @Environment(\.glassClarity) private var clarity
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.colorScheme) private var scheme
  @State private var state: SpacesState?
  @State private var page: String?

  var body: some View {
    VStack(spacing: 0) {
      header
      content
      if pages.count > 1 {
        spaceFooter
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    .background {
      SpacesBackdrop(look: currentLook)
        .ignoresSafeArea()
    }
    .presentationDetents(isCompact ? [.medium] : [.large])
    .presentationDragIndicator(.hidden)
    .task {
      let next = await store.source.spaces()
      state = next
      page = next.pages.first { $0.id == (page ?? next.currentId) }?.id ?? next.pages.first?.id
    }
    .onChange(of: page) { _, next in
      guard let next, spaceDirectory?.currentSpaceID != next else { return }
      spaceDirectory?.selectSpace(id: next)
    }
  }

  private var isCompact: Bool {
    guard let state else { return false }
    if case .on = state.sync { return state.pages.isEmpty }
    return true
  }

  private var pages: [SpacePage] {
    guard let state, case .on = state.sync else { return [] }
    return state.pages
  }

  private var currentSpace: SpacePage? {
    pages.first { $0.id == page } ?? pages.first
  }

  private var currentLook: SpaceLook {
    currentSpace?.look ?? app.spaceLook
  }

  private var header: some View {
    HStack(spacing: Spacing.tight) {
      VStack(alignment: .leading, spacing: Spacing.scale[2]) {
        SpacesTitle(pages: pages, current: currentSpace, selection: pageSelection)
        if case .on(let attention?) = state?.sync {
          Label(attention.message, systemImage: attention.systemImage)
            .textRole(.tiny)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .lineLimit(1)
        } else if let device = currentSpace?.devices.first(where: { !$0.links.isEmpty }) ?? currentSpace?.devices.first {
          Label(device.name, systemImage: device.kind.systemImage)
            .textRole(.tiny)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .lineLimit(1)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      Button("Close", systemImage: "xmark") { dismiss() }
        .labelStyle(.iconOnly)
        .textRole(.body).fontWeight(.medium)
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .buttonStyle(.ardiaGlyphOnGlass)
        .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .circle)
    }
    .padding(.horizontal, Spacing.page)
    .padding(.top, Spacing.medium)
    .padding(.bottom, Spacing.tight)
  }

  private var spaceFooter: some View {
    HStack(spacing: Spacing.tight) {
      ForEach(pages) { space in
        let selected = space.id == currentSpace?.id
        let tint = RGBA(SpaceInk.accent(for: space.look, dark: scheme == .dark).glyph).color
        Button {
          withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { page = space.id }
        } label: {
          Image(systemName: space.symbol ?? "square.stack")
            .textRole(.supporting)
            .fontWeight(selected ? .semibold : .regular)
            .foregroundStyle(selected ? tint : SemanticColor.supporting.color.opacity(0.65))
            .frame(minWidth: HitTarget.minimum, minHeight: HitTarget.minimum)
            .contentShape(.circle)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .accessibilityLabel(Text(space.name))
        .accessibilityAddTraits(selected ? .isSelected : [])
      }
    }
    .padding(.horizontal, Spacing.tight)
    .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .capsule)
    .padding(.vertical, Spacing.tight)
  }

  private var pageSelection: Binding<String?> {
    Binding(
      get: { currentSpace?.id },
      set: { next in withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { page = next } }
    )
  }

  @ViewBuilder
  private var content: some View {
    if let state {
      switch state.sync {
      case .off:
        ContentUnavailableView {
          Label("Sync With Your Mac", systemImage: "laptopcomputer.and.iphone")
        } description: {
          Text("See your Mac’s Spaces, pinned tabs and open tabs.")
        } actions: {
          Button("Set Up Sync") { app.send(.present(.settings(page: "sync"))) }
            .buttonStyle(.glassProminent)
            .controlSize(.large)
        }
      case .connecting:
        ProgressView("Connecting to your Mac…")
          .frame(maxHeight: .infinity)
      case .on:
        if state.pages.isEmpty {
          ContentUnavailableView("No Spaces", systemImage: "square.stack")
        } else {
          TabView(selection: $page) {
            ForEach(state.pages) { space in
              SpacePageView(space: space)
                .tag(Optional(space.id))
            }
          }
          .tabViewStyle(.page(indexDisplayMode: .never))
        }
      }
    } else {
      ProgressView()
        .frame(maxHeight: .infinity)
    }
  }
}

struct SpacesTitle: View {
  let pages: [SpacePage]
  let current: SpacePage?
  let selection: Binding<String?>

  var body: some View {
    if pages.count > 1, let current {
      Menu {
        ForEach(pages) { space in
          let selected = space.id == current.id
          Button {
            selection.wrappedValue = space.id
          } label: {
            Label(space.name, systemImage: selected ? "checkmark" : (space.symbol ?? "square.stack"))
          }
        }
      } label: {
        HStack(spacing: Spacing.tight) {
          if let symbol = current.symbol {
            Image(systemName: symbol)
              .textRole(.supporting)
              .foregroundStyle(SemanticColor.icon.scheme.style)
          }
          Text(current.name)
            .textRole(.label)
            .lineLimit(1)
          Image(systemName: "chevron.down")
            .textRole(.caption)
            .fontWeight(.semibold)
            .foregroundStyle(SemanticColor.icon.scheme.style)
            .accessibilityHidden(true)
        }
        .foregroundStyle(SemanticColor.text.scheme.style)
        .frame(minHeight: HitTarget.minimum)
        .contentShape(.rect)
      }
      .menuIndicator(.hidden)
      .tint(SemanticColor.text.color)
      .accessibilityLabel(Text("Space"))
      .accessibilityValue(Text(current.name))
      .accessibilityHint(Text("Switch to another Space"))
    } else {
      Group {
        if let current { Text(current.name) } else { Text("Spaces") }
      }
      .textRole(.label)
      .lineLimit(1)
      .frame(minHeight: HitTarget.minimum)
      .accessibilityAddTraits(.isHeader)
    }
  }
}

struct SpacesBackdrop: View {
  let look: SpaceLook

  @Environment(\.colorScheme) private var scheme

  var body: some View {
    SpaceGradient(look: look, incognito: false, dark: scheme == .dark)
  }
}

struct SpacePageView: View {
  let space: SpacePage

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.colorScheme) private var scheme
  @Environment(\.dynamicTypeSize) private var typeSize
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.glassClarity) private var clarity
  @ScaledMetric(relativeTo: .body) private var icon: CGFloat = FaviconSize.row
  @State private var openFolderID: String?
  @State private var open: Set<String> = []

  private var columns: [GridItem] {
    let count = typeSize.isAccessibilitySize ? 3 : 4
    return Array(repeating: GridItem(.flexible(), spacing: Spacing.tight), count: count)
  }

  private var accent: Color {
    RGBA(SpaceInk.accent(for: space.look, dark: scheme == .dark).ink).color
  }

  private var selectedFolder: SpaceFolder? {
    guard let openFolderID else { return nil }
    return space.folders.first { $0.id == openFolderID }
  }

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: Spacing.medium) {
        if space.isEmpty {
          ContentUnavailableView("Empty Space", systemImage: "square.dashed")
            .frame(minHeight: 200)
        }
        if !space.pinned.isEmpty || !space.folders.isEmpty {
          tileGrid
        }
        if let folder = selectedFolder {
          folderDrawer(folder)
            .transition(.opacity.combined(with: .move(edge: .top)))
        }
        let pinnedTree = SpaceTreeRow.rows(space.pinnedTabs, open: open, parent: "pinned")
        if !pinnedTree.isEmpty {
          VStack(alignment: .leading, spacing: 0) {
            ForEach(pinnedTree) { item in
              treeRow(item)
            }
          }
        }
        let activeDevices = space.devices.filter { !$0.links.isEmpty }
        ForEach(Array(activeDevices.enumerated()), id: \.element.id) { index, device in
          VStack(alignment: .leading, spacing: Spacing.hairline) {
            if activeDevices.count > 1 {
              deviceDivider(device)
            } else if index == 0, !space.pinned.isEmpty || !space.folders.isEmpty || !space.pinnedTabs.isEmpty {
              Rectangle()
                .fill(SemanticColor.border.color)
                .frame(height: 1)
                .padding(.horizontal, Spacing.small)
                .padding(.vertical, Spacing.hairline)
            }
            VStack(alignment: .leading, spacing: 0) {
              ForEach(device.links) { link in
                compactRow(link)
              }
            }
          }
        }
      }
      .padding(.horizontal, Spacing.page)
      .padding(.top, Spacing.tight)
      .padding(.bottom, Spacing.large)
    }
    .scrollIndicators(.hidden)
    .scrollEdgeEffectStyle(.soft, for: .bottom)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: openFolderID)
  }

  private var tileGrid: some View {
    LazyVGrid(columns: columns, spacing: Spacing.tight) {
      ForEach(space.pinned) { link in
        Button {
          store.open(link.url, app: app)
        } label: {
          Favicon(image: SiteIconImages.image(for: link.url, dark: scheme == .dark), pageURL: link.url, size: FaviconSize.tile)
            .frame(maxWidth: .infinity)
            .frame(height: 54)
            .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .linkMenu(title: link.displayTitle, url: link.url, host: link.host)
        .accessibilityLabel(Text(link.displayTitle))
      }
      ForEach(space.folders) { folder in
        let active = openFolderID == folder.id
        Button {
          withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) {
            openFolderID = active ? nil : folder.id
          }
        } label: {
          folderMosaic(folder)
            .frame(maxWidth: .infinity)
            .frame(height: 54)
            .clarityGlass(
              active ? clarity.glass.interactive().tint(accent.opacity(0.28)) : clarity.glass.interactive(),
              clarity: clarity,
              in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            )
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .accessibilityLabel(Text(folder.title))
        .accessibilityValue(Text(active ? "Expanded" : "Collapsed"))
      }
    }
  }

  private func folderMosaic(_ folder: SpaceFolder) -> some View {
    let preview = Array(folder.links.prefix(4))
    return LazyVGrid(columns: [GridItem(.fixed(14), spacing: 3), GridItem(.fixed(14), spacing: 3)], spacing: 3) {
      ForEach(preview) { link in
        Favicon(image: SiteIconImages.image(for: link.url, dark: scheme == .dark), pageURL: link.url, size: 14)
      }
    }
    .frame(width: 31, height: 31)
  }

  private func folderDrawer(_ folder: SpaceFolder) -> some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack {
        Text(folder.title)
          .textRole(.caption)
          .fontWeight(.semibold)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .lineLimit(1)
        Spacer()
        Text("\(folder.links.count)")
          .textRole(.tiny)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
      }
      .padding(.horizontal, Spacing.small)
      .padding(.top, Spacing.small)
      .padding(.bottom, Spacing.hairline)
      ForEach(folder.links) { link in
        compactRow(link)
      }
    }
    .padding(.bottom, Spacing.hairline)
    .clarityGlass(clarity.glass, clarity: clarity, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
  }

  private func deviceDivider(_ device: SpaceDevice) -> some View {
    HStack(spacing: Spacing.small) {
      Image(systemName: device.kind.systemImage)
        .textRole(.caption)
        .fontWeight(.semibold)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .frame(width: FaviconSize.row)
        .accessibilityHidden(true)
      Text(device.name)
        .textRole(.caption)
        .fontWeight(.semibold)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .lineLimit(1)
        .fixedSize(horizontal: true, vertical: false)
        .layoutPriority(1)
        .accessibilityAddTraits(.isHeader)
      Rectangle()
        .fill(SemanticColor.border.color)
        .frame(height: 1)
    }
    .padding(.horizontal, Spacing.small)
    .padding(.top, Spacing.hairline)
  }

  private func indent(_ depth: Int) -> CGFloat {
    CGFloat(min(depth, 6)) * Spacing.small
  }

  private func compactRow(_ link: SpaceLink, depth: Int = 0) -> some View {
    Button {
      store.open(link.url, app: app)
    } label: {
      HStack(spacing: Spacing.small) {
        Favicon(image: SiteIconImages.image(for: link.url, dark: scheme == .dark), pageURL: link.url, size: FaviconSize.row)
        Text(link.displayTitle)
          .textRole(.supporting)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .lineLimit(1)
          .frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.leading, indent(depth))
      .padding(.horizontal, Spacing.small)
      .frame(maxWidth: .infinity, minHeight: HitTarget.minimum, alignment: .leading)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .linkMenu(title: link.displayTitle, url: link.url, host: link.host)
  }

  @ViewBuilder
  private func treeRow(_ item: SpaceTreeRow) -> some View {
    if let link = item.node.link {
      compactRow(link, depth: item.depth)
    } else {
      Button {
        withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) {
          if open.contains(item.id) { open.remove(item.id) } else { open.insert(item.id) }
        }
      } label: {
        HStack(spacing: Spacing.small) {
          Image(systemName: item.isOpen ? "folder.fill" : "folder")
            .foregroundStyle(SemanticColor.icon.scheme.style)
            .frame(width: min(icon, 40))
          Text(item.node.displayTitle)
            .textRole(.supporting)
            .foregroundStyle(SemanticColor.text.scheme.style)
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
          Image(systemName: "chevron.right")
            .textRole(.caption)
            .fontWeight(.semibold)
            .foregroundStyle(SemanticColor.icon.scheme.style)
            .rotationEffect(.degrees(item.isOpen ? 90 : 0))
            .accessibilityHidden(true)
        }
        .padding(.leading, indent(item.depth))
        .padding(.horizontal, Spacing.small)
        .frame(maxWidth: .infinity, minHeight: HitTarget.minimum, alignment: .leading)
        .contentShape(.rect)
      }
      .buttonStyle(.ardiaRow)
      .accessibilityLabel(Text(item.node.displayTitle))
      .accessibilityValue(Text(item.isOpen ? "Expanded" : "Collapsed"))
      .accessibilityHint(Text(item.isOpen ? "Hides the folder’s items." : "Shows the folder’s items."))
    }
  }
}
#endif
