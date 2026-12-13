#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct LibraryView: View {
  let showsPicker: Bool
  @State private var section: LibrarySection
  @State private var path = NavigationPath()
  @State private var confirmingDeleteDownloads = false
  @State private var downloadsVersion = 0
  @State private var isEmpty = false
  @State private var hasFiles = false
  @State private var width: CGFloat = 0

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.dismiss) private var dismiss

  init(initial: LibrarySection, showsPicker: Bool) {
    _section = State(initialValue: initial)
    self.showsPicker = showsPicker
  }

  var body: some View {
    let empty = isEmpty && path.isEmpty
    NavigationStack(path: $path) {
      Group {
        switch section {
        case .history: HistoryList()
        case .bookmarks: BookmarksList(parent: nil, title: nil)
        case .downloads: DownloadsList(version: downloadsVersion)
        }
      }
      .navigationTitle(section.title)
      .navigationBarTitleDisplayMode(.inline)
      .navigationDestination(for: BookmarkNode.self) { folder in
        BookmarksList(parent: folder.id, title: folder.displayTitle)
      }
      .toolbar {
        if showsPicker {
          ToolbarItem(placement: .principal) {
            LibrarySwitcher(section: $section, budget: CGFloat(LibrarySwitcherFit.toolbarBudget(windowWidth: Double(width))))
          }
        }
        ToolbarItem(placement: .primaryAction) {
          Menu {
            if section == .downloads {
              Button("Delete All…", systemImage: "trash", role: .destructive) { confirmingDeleteDownloads = true }
                .disabled(!hasFiles)
            }
            Button("Clear Browsing Data", systemImage: "trash.circle") {
              app.send(.present(.settings(page: "clearData")))
            }
          } label: {
            Label("More", systemImage: "ellipsis")
          }
        }
        ToolbarItem(placement: .confirmationAction) {
          Button("Done") { dismiss() }
            .fontWeight(.semibold)
        }
      }
      .onPreferenceChange(LibraryEmptyKey.self) { isEmpty = $0 }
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
    .presentationDetents(empty ? [.medium] : [.large])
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
    case .downloads: String(localized: "Downloads")
    }
  }

  var systemImage: String {
    switch self {
    case .history: "clock"
    case .bookmarks: "book"
    case .downloads: "arrow.down.circle"
    }
  }
}

struct LibraryEmptyKey: PreferenceKey {
  static let defaultValue = false

  static func reduce(value: inout Bool, nextValue: () -> Bool) {
    value = value || nextValue()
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
