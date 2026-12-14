#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SpacesSheet: View {
  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @Environment(\.colorScheme) private var scheme
  @Environment(\.glassClarity) private var clarity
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
      page = page ?? next.currentId ?? next.pages.first?.id
    }
  }

  private var isCompact: Bool {
    guard let state else { return false }
    if case .on = state.sync { return state.pages.isEmpty }
    return true
  }

  private var currentLook: SpaceLook {
    state?.pages.first { $0.id == page }?.look ?? app.spaceLook
  }

  private var header: some View {
    HStack {
      Button {
        app.send(.present(.archive))
      } label: {
        Label("Archive", systemImage: "archivebox")
          .labelStyle(.iconOnly)
          .font(.system(size: 17, weight: .medium))
          .frame(width: HitTarget.minimum, height: HitTarget.minimum)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .circle)
      Spacer()
      VStack(spacing: 2) {
        Text("Spaces").font(.headline)
        if case .on(let attention?) = state?.sync {
          Label(attention.message, systemImage: attention.systemImage)
            .font(.caption)
            .foregroundStyle(.secondary)
            .lineLimit(1)
        }
      }
      Spacer()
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
              SpacePageView(space: space, reservesPageDots: state.pages.count > 1)
                .tag(Optional(space.id))
            }
          }
          .tabViewStyle(.page(indexDisplayMode: state.pages.count > 1 ? .always : .never))
          .indexViewStyle(.page(backgroundDisplayMode: .interactive))
        }
      }
    } else {
      ProgressView()
        .frame(maxHeight: .infinity)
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
  let reservesPageDots: Bool

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @State private var expanded: Set<String> = []

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: Spacing.large) {
        Label(space.name, systemImage: space.symbol ?? "square.stack")
          .font(.title2.weight(.semibold))
          .accessibilityAddTraits(.isHeader)
        if space.isEmpty {
          ContentUnavailableView("Empty Space", systemImage: "square.dashed")
            .frame(minHeight: 200)
        }
        if !space.pinned.isEmpty {
          SpacesSection(title: "Pinned", symbol: "pin") {
            ForEach(space.pinned) { link in row(link) }
          }
        }
        ForEach(space.folders) { folder in
          SpacesSection(title: folder.title, symbol: "folder") {
            ForEach(folder.links) { link in row(link) }
          }
        }
        ForEach(space.devices) { device in
          if !device.links.isEmpty {
            SpacesSection(title: device.name, symbol: device.kind.systemImage) {
              ForEach(device.shown(expanded: expanded.contains(device.id))) { link in row(link) }
              if device.needsShowAll, !expanded.contains(device.id) {
                Button("Show All \(device.links.count)") {
                  withAnimation(Motion.layout.animation) { _ = expanded.insert(device.id) }
                }
                .font(.subheadline.weight(.medium))
                .padding(.vertical, 10)
                .padding(.horizontal, Spacing.page)
              }
            }
          }
        }
      }
      .padding(.horizontal, Spacing.page)
      .padding(.bottom, Spacing.large)
    }
    .scrollIndicators(.hidden)
    .scrollEdgeEffectStyle(.soft, for: .bottom)
    .padding(.bottom, reservesPageDots ? 36 : 0)
  }

  private func row(_ link: SpaceLink) -> some View {
    Button {
      store.open(link.url, app: app)
    } label: {
      LinkRow(title: link.displayTitle, url: link.url) { Text(link.host) }
        .padding(.horizontal, Spacing.page)
        .padding(.vertical, Spacing.hairline)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
    .buttonStyle(.ardiaRow)
    .linkMenu(title: link.displayTitle, url: link.url, host: link.host)
  }
}

struct SpacesSection<Content: View>: View {
  let title: String
  let symbol: String
  @ViewBuilder let content: Content

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.tight) {
      Label(title, systemImage: symbol)
        .font(.subheadline.weight(.semibold))
        .foregroundStyle(.secondary)
        .padding(.leading, Spacing.hairline)
        .accessibilityAddTraits(.isHeader)
      VStack(alignment: .leading, spacing: 0) {
        content
      }
      .padding(.vertical, 6)
      .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.panel, style: .continuous))
    }
  }
}
#endif
