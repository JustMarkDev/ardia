#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct ReadingListView: View {
  static let loadLimit = 500

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @State private var load: ReadingListLoad = .loading
  @State private var loadAttempt = 0
  @State private var failedEdit: ReadingListEdit?
  @State private var filter: ReadingListFilter = .unread
  @State private var query = ""

  var body: some View {
    VStack(spacing: 0) {
      Picker("Show", selection: $filter.animation(Motion.snap.animation)) {
        ForEach(ReadingListFilter.allCases) { Text($0.title).tag($0) }
      }
      .pickerStyle(.segmented)
      .padding(.horizontal, Spacing.page)
      .padding(.vertical, Spacing.tight)
      content
        .frame(maxHeight: .infinity)
    }
    .background(Color(.systemGroupedBackground))
    .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search Reading List")
    .task(id: loadAttempt) {
      let result = await ReadingListLoad.fetch(from: store.source, limit: Self.loadLimit)
      guard !Task.isCancelled else { return }
      load = result
    }
    .alert(Text(failedEdit?.failureTitle ?? ""), isPresented: failureShown, presenting: failedEdit) { _ in
      Button("OK", role: .cancel) {}
    } message: { _ in
      Text("Your Reading List was reloaded to show what’s saved.")
    }
  }

  private var failureShown: Binding<Bool> {
    Binding(get: { failedEdit != nil }, set: { if !$0 { failedEdit = nil } })
  }

  @ViewBuilder
  private var content: some View {
    switch load {
    case .loading:
      Color.clear
    case .failed:
      ContentUnavailableView {
        Label("Couldn’t Load Reading List", systemImage: "exclamationmark.triangle")
      } description: {
        Text("Something went wrong reading your saved pages.")
      } actions: {
        Button("Retry", action: retry)
          .buttonStyle(.ardia(.secondary))
      }
    case .loaded(let entries):
      let shown = filter.shown(entries, query: query)
      if shown.isEmpty {
        empty(hasEntries: !entries.isEmpty)
      } else {
        List {
          Section {
            ForEach(shown) { entry in
              ReadingListRow(
                entry: entry,
                onOpen: { open(entry) },
                onToggleRead: { setRead(entry, read: !entry.isRead) },
                onRemove: { remove(entry) }
              )
            }
          }
        }
        .modifier(LibraryListStyle())
      }
    }
  }

  private func retry() {
    load = .loading
    loadAttempt += 1
  }

  @ViewBuilder
  private func empty(hasEntries: Bool) -> some View {
    if !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
      ContentUnavailableView.search(text: query)
    } else if filter == .unread && hasEntries {
      ContentUnavailableView {
        Label("All Caught Up", systemImage: "checkmark.circle")
      } description: {
        Text("You’ve read everything on your Reading List.")
      } actions: {
        Button("Show All") { withAnimation(Motion.snap.animation) { filter = .all } }
          .buttonStyle(.ardia(.secondary))
      }
    } else {
      ContentUnavailableView("No Reading List Items", systemImage: LibrarySection.readingList.systemImage, description: Text("Pages you save to read later show up here."))
    }
  }

  private func open(_ entry: ReadingListEntry) {
    if !entry.isRead { setRead(entry, read: true) }
    store.open(entry.url, app: app)
  }

  private func setRead(_ entry: ReadingListEntry, read: Bool) {
    apply(.setRead(url: entry.url, readAt: read ? store.now() : nil))
  }

  private func remove(_ entry: ReadingListEntry) {
    apply(.remove(url: entry.url))
  }

  private func apply(_ edit: ReadingListEdit) {
    let source = store.source
    withAnimation(Motion.snap.animation) { load = load.applying(edit) }
    Task {
      guard let recovered = await edit.commit(to: source, limit: Self.loadLimit) else { return }
      withAnimation(Motion.snap.animation) { load = recovered }
      failedEdit = edit
    }
  }
}

struct ReadingListRow: View {
  let entry: ReadingListEntry
  let onOpen: () -> Void
  let onToggleRead: () -> Void
  let onRemove: () -> Void

  @Environment(\.dynamicTypeSize) private var typeSize
  @ScaledMetric(relativeTo: .footnote) private var dot: CGFloat = Spacing.tight

  var body: some View {
    let added = entry.addedAt.formatted(.relative(presentation: .named))
    let detail = entry.host.isEmpty ? added : typeSize.isAccessibilitySize ? entry.host : "\(entry.host) · \(added)"
    Button(action: onOpen) {
      LinkRow(title: entry.displayTitle, url: entry.url) {
        HStack(spacing: Spacing.hairline) {
          if !entry.isRead {
            Circle()
              .fill(.tint)
              .frame(width: dot, height: dot)
              .accessibilityHidden(true)
          }
          Text(detail)
        }
      }
    }
    .buttonStyle(.ardiaRow)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text("\(entry.displayTitle), \(entry.host), \(entry.isRead ? String(localized: "Read") : String(localized: "Unread"))"))
    .accessibilityAddTraits(.isButton)
    .accessibilityAction(named: Text(readTitle), onToggleRead)
    .accessibilityAction(named: Text("Remove"), onRemove)
    .swipeActions(edge: .leading, allowsFullSwipe: true) {
      Button(readTitle, systemImage: readSymbol, action: onToggleRead)
        .tint(SemanticColor.accent.color)
    }
    .swipeActions(edge: .trailing, allowsFullSwipe: true) {
      Button("Remove", systemImage: "trash", role: .destructive, action: onRemove)
        .tint(SemanticColor.destructive.color)
    }
    .linkMenu(title: entry.displayTitle, url: entry.url, host: entry.host, open: onOpen) {
      Button(readTitle, systemImage: readSymbol, action: onToggleRead)
      Divider()
      Button("Remove", systemImage: "trash", role: .destructive, action: onRemove)
    }
  }

  private var readTitle: String {
    entry.isRead ? String(localized: "Mark as Unread") : String(localized: "Mark as Read")
  }

  private var readSymbol: String {
    entry.isRead ? "envelope.badge" : "envelope.open"
  }
}
#endif
