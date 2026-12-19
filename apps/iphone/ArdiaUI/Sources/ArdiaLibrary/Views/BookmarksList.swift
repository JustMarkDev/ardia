#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct BookmarksList: View {
  let parent: String?
  let query: String

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @State private var nodes: [BookmarkNode]?
  @State private var syncOn = true

  var body: some View {
    Group {
      if let nodes {
        if nodes.isEmpty {
          if !query.isEmpty {
            ContentUnavailableView.search(text: query)
          } else if parent != nil {
            ContentUnavailableView("Empty Folder", systemImage: "folder")
          } else if syncOn {
            ContentUnavailableView("No Bookmarks", systemImage: "book", description: Text("Bookmarks you save on your Mac show up here."))
          } else {
            ContentUnavailableView {
              Label("No Bookmarks", systemImage: "book")
            } description: {
              Text("Sync with your Mac to see its bookmarks here.")
            } actions: {
              Button("Set Up Sync") { app.send(.present(.settings(page: "sync"))) }
                .buttonStyle(.glassProminent)
                .controlSize(.large)
            }
          }
        } else {
          List {
            if parent == nil && query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
              let bar = nodes.filter(\.inBookmarksBar)
              let other = nodes.filter { !$0.inBookmarksBar }
              if !bar.isEmpty { Section("Bookmarks Bar") { rows(bar) } }
              if !other.isEmpty { Section("Other Bookmarks") { rows(other) } }
            } else {
              Section { rows(nodes) }
            }
          }
          .modifier(LibraryListStyle())
        }
      } else {
        Color.clear
      }
    }
    .task {
      if case .off = await store.source.spaces().sync { syncOn = false }
    }
    .task(id: query) {
      let source = store.source
      let result: [BookmarkNode]
      if query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
        result = (try? await source.bookmarks(parent: parent)) ?? []
      } else {
        do { try await Task.sleep(for: .milliseconds(120)) } catch { return }
        result = (try? await source.searchBookmarks(query: query)) ?? []
      }
      guard !Task.isCancelled else { return }
      nodes = result
    }
  }

  private func rows(_ nodes: [BookmarkNode]) -> some View {
    ForEach(nodes) { node in
      if node.isFolder {
        NavigationLink(value: node) {
          LabeledContent {
            Text(node.childCount, format: .number)
          } label: {
            Label(node.displayTitle, systemImage: "folder")
          }
        }
      } else {
        BookmarkRow(bookmark: node) { if let url = node.url { store.open(url, app: app) } }
      }
    }
  }
}

struct BookmarkFolderView: View {
  let folder: BookmarkNode

  @State private var query = ""

  var body: some View {
    BookmarksList(parent: folder.id, query: query)
      .navigationTitle(folder.displayTitle)
      .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: LibrarySection.bookmarks.searchPrompt ?? "")
  }
}

struct BookmarkRow: View {
  let bookmark: BookmarkNode
  let onOpen: () -> Void

  var body: some View {
    Button(action: onOpen) {
      LinkRow(title: bookmark.displayTitle, url: bookmark.url) {
        Text(bookmark.host)
      }
    }
    .buttonStyle(.ardiaRow)
    .linkMenu(title: bookmark.displayTitle, url: bookmark.url ?? "", host: bookmark.host, open: onOpen)
  }
}
#endif
