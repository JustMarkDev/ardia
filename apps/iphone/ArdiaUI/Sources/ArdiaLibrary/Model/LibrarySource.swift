import Foundation

public protocol LibrarySource: AnyObject, Sendable {
  func archived(query: String) async throws -> [ArchivedTab]
  func deleteArchived(ids: [String]) async throws
  func clearArchive() async throws
  func archiveInterval() -> ArchiveInterval
  func setArchiveInterval(_ interval: ArchiveInterval) throws
  func history(query: String) async throws -> [HistoryVisit]
  func recentHistory(limit: Int) async throws -> [HistoryVisit]
  func deleteVisits(ids: [String]) async throws
  func bookmarks(parent: String?) async throws -> [BookmarkNode]
  func searchBookmarks(query: String) async throws -> [BookmarkNode]
  func readingList(unreadOnly: Bool, limit: Int) async throws -> [ReadingListEntry]
  @discardableResult func addToReadingList(url: String, title: String) async throws -> ReadingListEntry
  func markReadingListItem(url: String, read: Bool) async throws
  func removeFromReadingList(urls: [String]) async throws
  func downloads() async throws -> [DownloadItem]
  func removeDownloads(ids: [String]) async throws
  func cancelDownload(id: String) async throws
  func retryDownload(id: String) async throws
  func spaces() async -> SpacesState
  func syncNow() async
}
