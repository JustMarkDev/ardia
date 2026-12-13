import Foundation

nonisolated public struct ArchivedTab: Identifiable, Hashable, Sendable {
  public var id: String
  public var url: String
  public var title: String
  public var host: String
  public var archivedAt: Date

  public init(id: String, url: String, title: String, host: String, archivedAt: Date) {
    self.id = id
    self.url = url
    self.title = title
    self.host = host
    self.archivedAt = archivedAt
  }

  public var displayTitle: String { title.isEmpty ? (host.isEmpty ? url : host) : title }
}

nonisolated public struct HistoryVisit: Identifiable, Hashable, Sendable {
  public var id: String
  public var url: String
  public var title: String
  public var host: String
  public var visitedAt: Date
  public var fromThisDevice: Bool

  public init(id: String, url: String, title: String, host: String, visitedAt: Date, fromThisDevice: Bool) {
    self.id = id
    self.url = url
    self.title = title
    self.host = host
    self.visitedAt = visitedAt
    self.fromThisDevice = fromThisDevice
  }

  public var displayTitle: String { title.isEmpty ? (host.isEmpty ? url : host) : title }
}

nonisolated public struct BookmarkNode: Identifiable, Hashable, Sendable {
  public var id: String
  public var parentId: String?
  public var title: String
  public var url: String?
  public var host: String
  public var childCount: Int
  public var inBookmarksBar: Bool

  public init(id: String, parentId: String?, title: String, url: String?, host: String = "", childCount: Int = 0, inBookmarksBar: Bool = false) {
    self.id = id
    self.parentId = parentId
    self.title = title
    self.url = url
    self.host = host
    self.childCount = childCount
    self.inBookmarksBar = inBookmarksBar
  }

  public var isFolder: Bool { url == nil }

  public var displayTitle: String {
    if !title.isEmpty { return title }
    return isFolder ? "Untitled Folder" : host
  }
}

nonisolated public enum DownloadState: Hashable, Sendable {
  case waiting
  case running
  case failed
  case finished
}

nonisolated public struct DownloadItem: Identifiable, Hashable, Sendable {
  public var id: String
  public var fileName: String
  public var mimeType: String?
  public var expectedBytes: Int64?
  public var receivedBytes: Int64
  public var state: DownloadState
  public var failure: String?
  public var startedAt: Date
  public var finishedAt: Date?
  public var fileURL: URL?

  public init(
    id: String,
    fileName: String,
    mimeType: String? = nil,
    expectedBytes: Int64? = nil,
    receivedBytes: Int64 = 0,
    state: DownloadState,
    failure: String? = nil,
    startedAt: Date,
    finishedAt: Date? = nil,
    fileURL: URL? = nil
  ) {
    self.id = id
    self.fileName = fileName
    self.mimeType = mimeType
    self.expectedBytes = expectedBytes
    self.receivedBytes = receivedBytes
    self.state = state
    self.failure = failure
    self.startedAt = startedAt
    self.finishedAt = finishedAt
    self.fileURL = fileURL
  }
}
