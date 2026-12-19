#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct LibraryView: View {
  let showsPicker: Bool
  @State private var section: LibrarySection
  @State private var queries: [LibrarySection: String] = [:]
  @State private var searching = false
  @State private var path = NavigationPath()
  @State private var confirmingDeleteDownloads = false
  @State private var downloadsVersion = 0
  @State private var hasFiles = false
  @State private var width: CGFloat = 0

  @Environment(LibraryStore.self) private var store
  @Environment(\.dismiss) private var dismiss

  init(initial: LibrarySection, showsPicker: Bool) {
    _section = State(initialValue: initial)
    self.showsPicker = showsPicker
  }

  var body: some View {
    NavigationStack(path: $path) {
      LibraryPager(section: $section, page: page)
      .background { searchField }
      .onChange(of: section) { searching = false }
      .navigationTitle(section.title)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar(removing: showsPicker ? .title : nil)
      .navigationDestination(for: BookmarkNode.self) { folder in
        BookmarkFolderView(folder: folder)
      }
      .toolbar {
        if showsPicker {
          ToolbarItem(placement: .topBarLeading) {
            LibrarySwitcher(section: $section, budget: CGFloat(LibrarySwitcherFit.toolbarBudget(windowWidth: Double(width))))
          }
          .sharedBackgroundVisibility(.hidden)
        }
        ToolbarItem(placement: .confirmationAction) {
          Button("Done") { dismiss() }
            .fontWeight(.semibold)
        }
        if section == .downloads, hasFiles {
          ToolbarItem(placement: .bottomBar) {
            Button("Delete All Downloads", systemImage: "trash", role: .destructive) { confirmingDeleteDownloads = true }
              .foregroundStyle(SemanticColor.destructive.color)
          }
        }
      }
      .onPreferenceChange(LibraryHasFilesKey.self) { hasFiles = $0 }
      .confirmationDialog("Delete All Downloads?", isPresented: $confirmingDeleteDownloads, titleVisibility: .visible) {
        Button("Delete All", role: .destructive, action: deleteAllDownloads)
      } message: {
        Text("The files are removed from this iPhone.")
      }
    }
    .onGeometryChange(for: CGFloat.self) { proxy in
      proxy.size.width
    } action: { newWidth in
      width = newWidth
    }
    .presentationDetents([.large])
  }

  @ViewBuilder
  private func page(_ item: LibrarySection) -> some View {
    let query = queries[item] ?? ""
    switch item {
    case .history: HistoryList(query: query)
    case .bookmarks: BookmarksList(parent: nil, query: query)
    case .readingList: ReadingListView(query: query)
    case .downloads: DownloadsList(version: downloadsVersion)
    }
  }

  @ViewBuilder
  private var searchField: some View {
    if let prompt = section.searchPrompt {
      Color.clear
        .searchable(text: query, isPresented: $searching, placement: .navigationBarDrawer(displayMode: .always), prompt: prompt)
    }
  }

  private var query: Binding<String> {
    Binding(get: { queries[section] ?? "" }, set: { queries[section] = $0 })
  }

  private func deleteAllDownloads() {
    let source = store.source
    Task {
      let all = (try? await source.downloads()) ?? []
      try? await source.removeDownloads(ids: all.map(\.id))
      downloadsVersion += 1
    }
  }
}

extension LibrarySection {
  var title: String {
    switch self {
    case .history: String(localized: "History")
    case .bookmarks: String(localized: "Bookmarks")
    case .readingList: String(localized: "Reading List")
    case .downloads: String(localized: "Downloads")
    }
  }

  var systemImage: String {
    switch self {
    case .history: "clock"
    case .bookmarks: "book"
    case .readingList: "eyeglasses"
    case .downloads: "arrow.down.circle"
    }
  }
}

struct LibraryHasFilesKey: PreferenceKey {
  static let defaultValue = false

  static func reduce(value: inout Bool, nextValue: () -> Bool) {
    value = value || nextValue()
  }
}

struct LibraryListStyle: ViewModifier {
  func body(content: Content) -> some View {
    content
      .listStyle(.insetGrouped)
      .scrollDismissesKeyboard(.immediately)
  }
}
#endif
