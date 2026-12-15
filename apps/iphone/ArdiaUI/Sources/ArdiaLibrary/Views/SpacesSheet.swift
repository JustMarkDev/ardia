#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SpacesSheet: View {
  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @Environment(\.glassClarity) private var clarity
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var state: SpacesState?
  @State private var page: String?

  var body: some View {
    VStack(spacing: 0) {
      header
      content
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    .background {
      SpacesBackdrop(look: currentLook)
        .ignoresSafeArea()
    }
    .presentationDetents(isCompact ? [.medium] : [.large])
    .presentationDragIndicator(.visible)
    .task {
      let next = await store.source.spaces()
      state = next
      page = next.pages.first { $0.id == (page ?? next.currentId) }?.id ?? next.pages.first?.id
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
      Color.clear
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .accessibilityHidden(true)
      VStack(spacing: 2) {
        SpacesTitle(pages: pages, current: currentSpace, selection: pageSelection)
        if case .on(let attention?) = state?.sync {
          Label(attention.message, systemImage: attention.systemImage)
            .font(.caption)
            .foregroundStyle(.secondary)
            .lineLimit(1)
        }
      }
      .frame(maxWidth: .infinity)
      Button("Close", systemImage: "xmark") { dismiss() }
        .labelStyle(.iconOnly)
        .font(.system(size: 17, weight: .medium))
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .buttonStyle(.ardiaGlyphOnGlass)
        .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .circle)
    }
    .padding(.horizontal, Spacing.page)
    .padding(.top, Spacing.medium)
    .padding(.bottom, Spacing.tight)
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
        Picker("Space", selection: selection) {
          ForEach(pages) { space in
            Label(space.name, systemImage: space.symbol ?? "square.stack")
              .tag(Optional(space.id))
          }
        }
        .pickerStyle(.inline)
      } label: {
        HStack(spacing: Spacing.hairline) {
          Text(current.name)
            .font(.headline)
            .lineLimit(1)
          Image(systemName: "chevron.down")
            .font(.footnote.weight(.semibold))
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
        }
        .foregroundStyle(.primary)
        .frame(minHeight: HitTarget.minimum)
        .contentShape(.rect)
      }
      .menuIndicator(.hidden)
      .tint(.primary)
      .accessibilityLabel(Text("Space"))
      .accessibilityValue(Text(current.name))
      .accessibilityHint(Text("Switch to another Space"))
    } else {
      Group {
        if let current { Text(current.name) } else { Text("Spaces") }
      }
      .font(.headline)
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
    let stops = SpaceInk.windowTintStops(for: look, dark: scheme == .dark)
    LinearGradient(colors: [RGBA(stops.0).color, RGBA(stops.1).color], startPoint: .top, endPoint: .bottom)
      .overlay(Color(.systemBackground).opacity(scheme == .dark ? 0.35 : 0.25))
  }
}

struct SpacePageView: View {
  let space: SpacePage

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @ScaledMetric(relativeTo: .body) private var icon: CGFloat = FaviconSize.row
  @State private var expanded: Set<String> = []
  @State private var open: Set<String> = []

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: Spacing.medium) {
        if space.isEmpty {
          ContentUnavailableView("Empty Space", systemImage: "square.dashed")
            .frame(minHeight: 200)
        }
        let pinned = space.pinnedRows(open: open)
        if !pinned.isEmpty {
          SpacesSection(title: "Pinned", symbol: "pin", items: pinned, row: treeRow)
        }
        ForEach(space.folders) { folder in
          SpacesSection(title: folder.title, symbol: "folder", items: folder.links) { row($0) }
        }
        let bookmarks = space.bookmarkRows(open: open)
        if !bookmarks.isEmpty {
          SpacesSection(title: "Bookmarks", symbol: "book", items: bookmarks, row: treeRow)
        }
        ForEach(space.devices) { device in
          if !device.links.isEmpty {
            SpacesSection(
              title: device.name,
              symbol: device.kind.systemImage,
              items: device.shown(expanded: expanded.contains(device.id)),
              row: { row($0) }
            ) {
              if device.needsShowAll, !expanded.contains(device.id) {
                Button("Show All \(device.links.count)") {
                  withAnimation(Motion.layout.animation) { _ = expanded.insert(device.id) }
                }
                .font(.subheadline.weight(.medium))
                .padding(.vertical, Spacing.tight)
                .padding(.horizontal, Spacing.page)
              }
            }
          }
        }
      }
      .padding(.horizontal, Spacing.page)
      .padding(.top, Spacing.hairline)
      .padding(.bottom, Spacing.large)
    }
    .scrollIndicators(.hidden)
    .scrollEdgeEffectStyle(.soft, for: .bottom)
  }

  private func indent(_ depth: Int) -> CGFloat {
    CGFloat(min(depth, 6)) * Spacing.medium
  }

  private func row(_ link: SpaceLink, depth: Int = 0) -> some View {
    Button {
      store.open(link.url, app: app)
    } label: {
      LinkRow(title: link.displayTitle, url: link.url, image: SiteIconImages.image(for: link.url, dark: scheme == .dark)) { Text(link.host) }
        .padding(.leading, indent(depth))
        .padding(.horizontal, Spacing.page)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
    .buttonStyle(.ardiaRow)
    .linkMenu(title: link.displayTitle, url: link.url, host: link.host)
  }

  @ViewBuilder
  private func treeRow(_ item: SpaceTreeRow) -> some View {
    if let link = item.node.link {
      row(link, depth: item.depth)
    } else {
      Button {
        withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) {
          if open.contains(item.id) { open.remove(item.id) } else { open.insert(item.id) }
        }
      } label: {
        HStack(spacing: Spacing.small) {
          Image(systemName: item.isOpen ? "folder.fill" : "folder")
            .foregroundStyle(.secondary)
            .frame(width: min(icon, 40))
          Text(item.node.displayTitle)
            .font(.body)
            .foregroundStyle(.primary)
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
          Image(systemName: "chevron.right")
            .font(.footnote.weight(.semibold))
            .foregroundStyle(.secondary)
            .rotationEffect(.degrees(item.isOpen ? 90 : 0))
            .accessibilityHidden(true)
        }
        .padding(.leading, indent(item.depth))
        .padding(.horizontal, Spacing.page)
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

struct SpacesSection<Item: Identifiable, Row: View, Footer: View>: View {
  let title: String
  let symbol: String
  let items: [Item]
  let row: (Item) -> Row
  @ViewBuilder let footer: Footer

  @Environment(\.dynamicTypeSize) private var typeSize
  @ScaledMetric(relativeTo: .body) private var icon: CGFloat = FaviconSize.row

  init(title: String, symbol: String, items: [Item], row: @escaping (Item) -> Row, @ViewBuilder footer: () -> Footer) {
    self.title = title
    self.symbol = symbol
    self.items = items
    self.row = row
    self.footer = footer()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.hairline) {
      Label(title, systemImage: symbol)
        .font(.footnote.weight(.medium))
        .imageScale(.small)
        .foregroundStyle(.secondary)
        .lineLimit(1)
        .padding(.leading, Spacing.hairline)
        .accessibilityAddTraits(.isHeader)
      VStack(alignment: .leading, spacing: 0) {
        ForEach(items.enumerated(), id: \.element.id) { index, item in
          if index > 0 { separator }
          row(item)
        }
        footer
      }
      .padding(.vertical, Spacing.hairline)
      .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.panel, style: .continuous))
    }
  }

  private var separatorInset: CGFloat {
    typeSize.isAccessibilitySize ? Spacing.page : Spacing.page + min(icon, 40) + Spacing.small
  }

  private var separator: some View {
    Divider()
      .opacity(0.6)
      .padding(.leading, separatorInset)
      .accessibilityHidden(true)
  }
}

extension SpacesSection where Footer == EmptyView {
  init(title: String, symbol: String, items: [Item], row: @escaping (Item) -> Row) {
    self.init(title: title, symbol: symbol, items: items, row: row) { EmptyView() }
  }
}
#endif
