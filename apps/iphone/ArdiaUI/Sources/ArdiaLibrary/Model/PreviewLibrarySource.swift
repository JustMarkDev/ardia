import ArdiaDesign
import Foundation
import Synchronization

public nonisolated final class PreviewLibrarySource: LibrarySource {
  private struct State {
    var archived: [ArchivedTab]
    var visits: [HistoryVisit]
    var bookmarks: [BookmarkNode]
    var downloads: [DownloadItem]
    var interval: ArchiveInterval
    var spaces: SpacesState
  }

  private let state: Mutex<State>

  public init(
    archived: [ArchivedTab] = [],
    visits: [HistoryVisit] = [],
    bookmarks: [BookmarkNode] = [],
    downloads: [DownloadItem] = [],
    interval: ArchiveInterval = .default,
    spaces: SpacesState = SpacesState(sync: .off)
  ) {
    state = Mutex(State(archived: archived, visits: visits, bookmarks: bookmarks, downloads: downloads, interval: interval, spaces: spaces))
  }

  public func archived(query: String) async throws -> [ArchivedTab] {
    let all = state.withLock { $0.archived }
    return all.filter { Self.matches(query, $0.title, $0.url) }.sorted { $0.archivedAt > $1.archivedAt }
  }

  public func deleteArchived(ids: [String]) async throws {
    let set = Set(ids)
    state.withLock { $0.archived.removeAll { set.contains($0.id) } }
  }

  public func clearArchive() async throws {
    state.withLock { $0.archived.removeAll() }
  }

  public func archiveInterval() -> ArchiveInterval {
    state.withLock { $0.interval }
  }

  public func setArchiveInterval(_ interval: ArchiveInterval) throws {
    state.withLock { $0.interval = interval }
  }

  public func history(query: String) async throws -> [HistoryVisit] {
    let all = state.withLock { $0.visits }
    return all.filter { Self.matches(query, $0.title, $0.url) }.sorted { $0.visitedAt > $1.visitedAt }
  }

  public func deleteVisits(ids: [String]) async throws {
    let set = Set(ids)
    state.withLock { $0.visits.removeAll { set.contains($0.id) } }
  }

  public func bookmarks(parent: String?) async throws -> [BookmarkNode] {
    state.withLock { $0.bookmarks.filter { $0.parentId == parent } }
  }

  public func searchBookmarks(query: String) async throws -> [BookmarkNode] {
    state.withLock { $0.bookmarks.filter { !$0.isFolder && Self.matches(query, $0.title, $0.url ?? "") } }
  }

  public func downloads() async throws -> [DownloadItem] {
    state.withLock { $0.downloads }
  }

  public func removeDownloads(ids: [String]) async throws {
    let set = Set(ids)
    state.withLock { $0.downloads.removeAll { set.contains($0.id) } }
  }

  public func cancelDownload(id: String) async throws {
    state.withLock { $0.downloads.removeAll { $0.id == id } }
  }

  public func retryDownload(id: String) async throws {
    state.withLock { state in
      guard let index = state.downloads.firstIndex(where: { $0.id == id }) else { return }
      state.downloads[index].state = .waiting
      state.downloads[index].failure = nil
      state.downloads[index].receivedBytes = 0
    }
  }

  public func spaces() async -> SpacesState {
    state.withLock { $0.spaces }
  }

  public func syncNow() async {}

  static func matches(_ query: String, _ fields: String...) -> Bool {
    let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return true }
    return fields.contains { $0.localizedStandardContains(trimmed) }
  }
}
