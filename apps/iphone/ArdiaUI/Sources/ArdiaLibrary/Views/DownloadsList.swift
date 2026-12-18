#if os(iOS)
import ArdiaDesign
import ArdiaShell
import QuickLook
import SwiftUI

struct DownloadsList: View {
  let version: Int

  @Environment(LibraryStore.self) private var store
  @State private var items: [DownloadItem]?
  @State private var previewing: URL?

  var body: some View {
    Group {
      if let items {
        if items.isEmpty {
          ContentUnavailableView("No Downloads", systemImage: "arrow.down.circle", description: Text("Files you download show up here."))
        } else {
          List {
            ForEach(DownloadSection.group(items)) { section in
              Section {
                ForEach(section.items) { item in
                  DownloadRow(item: item, onOpen: { previewing = item.fileURL }, onCancel: { cancel(item) }, onRetry: { retry(item) }, onDelete: { delete([item.id]) })
                }
                .onDelete { offsets in delete(offsets.map { section.items[$0].id }) }
              } header: {
                if let title = section.title { Text(title) }
              }
            }
          }
          .modifier(LibraryListStyle())
          .refreshable { await load() }
        }
      } else {
        Color.clear
      }
    }
    .preference(key: LibraryHasFilesKey.self, value: items?.contains { $0.state == .finished } ?? false)
    .quickLookPreview($previewing)
    .task(id: version) { await load() }
  }

  private func load() async {
    let result = (try? await store.source.downloads()) ?? []
    guard !Task.isCancelled else { return }
    items = result
  }

  private func cancel(_ item: DownloadItem) {
    let source = store.source
    Task {
      try? await source.cancelDownload(id: item.id)
      await load()
    }
  }

  private func retry(_ item: DownloadItem) {
    let source = store.source
    Task {
      try? await source.retryDownload(id: item.id)
      await load()
    }
  }

  private func delete(_ ids: [String]) {
    let source = store.source
    withAnimation { items?.removeAll { ids.contains($0.id) } }
    Task { try? await source.removeDownloads(ids: ids) }
  }
}

struct DownloadRow: View {
  let item: DownloadItem
  let onOpen: () -> Void
  let onCancel: () -> Void
  let onRetry: () -> Void
  let onDelete: () -> Void

  @ScaledMetric(relativeTo: .title2) private var glyph: CGFloat = 32

  private var finishedFile: URL? { item.state == .finished ? item.fileURL : nil }

  var body: some View {
    Group {
      if finishedFile != nil {
        Button(action: onOpen) { content }
          .buttonStyle(.ardiaRow)
          .accessibilityHint("Opens a preview.")
      } else {
        content
      }
    }
    .draggableLink(finishedFile)
    .contextMenu {
      if let url = finishedFile {
        Button("Open", systemImage: "eye", action: onOpen)
        ShareLink(item: url) { Label("Share", systemImage: "square.and.arrow.up") }
        Divider()
      }
      Button("Delete", systemImage: "trash", role: .destructive, action: onDelete)
    }
  }

  private var content: some View {
    HStack(spacing: Spacing.small) {
      summary
      switch item.state {
      case .running, .waiting:
        Button(action: onCancel) {
          Label("Cancel Download", systemImage: "xmark.circle.fill")
            .foregroundStyle(SemanticColor.icon.scheme.style)
            .frame(minWidth: HitTarget.minimum, minHeight: HitTarget.minimum)
        }
      case .failed:
        Button(action: onRetry) {
          Label("Retry Download", systemImage: "arrow.clockwise.circle.fill")
            .foregroundStyle(SemanticColor.accent.scheme.style)
            .frame(minWidth: HitTarget.minimum, minHeight: HitTarget.minimum)
        }
      case .finished:
        EmptyView()
      }
    }
    .labelStyle(.iconOnly)
    .buttonStyle(.ardiaGlyphOnGlass)
    .textRole(.heading)
    .padding(.vertical, Spacing.hairline)
    .frame(minHeight: HitTarget.minimum)
  }

  private var summary: some View {
    HStack(spacing: Spacing.small) {
      Image(systemName: DownloadText.symbol(item))
        .foregroundStyle(SemanticColor.icon.scheme.style)
        .frame(width: glyph)
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: Spacing.hairline) {
        Text(item.fileName)
          .textRole(.body)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .lineLimit(2)
          .truncationMode(.middle)
        if let progress = DownloadText.progress(item) {
          ProgressView(value: progress)
            .accessibilityHidden(true)
        }
        Text(DownloadText.detail(item))
          .textRole(.caption)
          .foregroundStyle((item.state == .failed ? SemanticColor.destructive : .supporting).scheme.style)
          .monospacedDigit()
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .accessibilityElement(children: .combine)
  }
}
#endif
