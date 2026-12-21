#if os(iOS)
import ArdiaDesign
import ArdiaShell
import Foundation
import QuickLook
import SwiftUI
import UIKit

struct DownloadsList: View {
  let version: Int

  @Environment(AppModel.self) private var app
  @Environment(LibraryStore.self) private var store
  @Environment(\.scenePhase) private var scenePhase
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
                  DownloadRow(
                    item: item,
                    onOpen: {
                      guard !app.hidesPrivateContent(in: scenePhase) else { return }
                      previewing = item.fileURL
                    },
                    onCancel: { cancel(item) },
                    onRetry: { retry(item) },
                    onDelete: { delete([item.id]) }
                  )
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
    .onChange(of: scenePhase) { _, phase in
      if app.hidesPrivateContent(in: phase) { dismissPrivatePreview() }
    }
    .onChange(of: app.isShowingPrivate) { wasPrivate, isPrivate in
      if wasPrivate && !isPrivate {
        dismissPrivatePreview()
        items = nil
      }
    }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
      if app.isShowingPrivate { dismissPrivatePreview() }
    }
    .task(id: DownloadsLoadKey(version: version, isPrivate: app.isShowingPrivate)) { await load() }
  }

  private func dismissPrivatePreview() {
    if previewing != nil {
      var transaction = Transaction()
      transaction.disablesAnimations = true
      withTransaction(transaction) { previewing = nil }
    }
    Self.dismissPresentedPrivateControllers()
  }

  private static func dismissPresentedPrivateControllers() {
    for scene in UIApplication.shared.connectedScenes {
      guard let windowScene = scene as? UIWindowScene else { continue }
      for window in windowScene.windows {
        var top = window.rootViewController
        while let next = top?.presentedViewController {
          if isPrivatePresentation(next) {
            next.dismiss(animated: false)
            break
          }
          top = next
        }
      }
    }
  }

  private static func isPrivatePresentation(_ controller: UIViewController) -> Bool {
    if controller is QLPreviewController || controller is UIActivityViewController { return true }
    if let navigation = controller as? UINavigationController {
      return navigation.viewControllers.contains { isPrivatePresentation($0) }
    }
    return controller.children.contains { isPrivatePresentation($0) }
  }

  private func load() async {
    let showingPrivate = app.isShowingPrivate
    let result = (try? await store.source.downloads()) ?? []
    guard !Task.isCancelled, app.isShowingPrivate == showingPrivate else { return }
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

private struct DownloadsLoadKey: Equatable {
  let version: Int
  let isPrivate: Bool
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
