import Foundation

nonisolated public struct ReadingListEntry: Identifiable, Hashable, Sendable {
  public var url: String
  public var title: String
  public var host: String
  public var addedAt: Date
  public var readAt: Date?

  public init(url: String, title: String, host: String, addedAt: Date, readAt: Date? = nil) {
    self.url = url
    self.title = title
    self.host = host
    self.addedAt = addedAt
    self.readAt = readAt
  }

  public var id: String { url }
  public var isRead: Bool { readAt != nil }
  public var displayTitle: String { title.isEmpty ? (host.isEmpty ? url : host) : title }
}

nonisolated public enum ReadingListFilter: String, Hashable, Sendable, CaseIterable, Identifiable {
  case unread
  case all

  public var id: String { rawValue }

  public var title: String {
    switch self {
    case .unread: String(localized: "Unread")
    case .all: String(localized: "All")
    }
  }

  public var unreadOnly: Bool { self == .unread }

  public func shown(_ entries: [ReadingListEntry], query: String) -> [ReadingListEntry] {
    let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
    return entries
      .filter { !unreadOnly || !$0.isRead }
      .filter { trimmed.isEmpty || $0.title.localizedStandardContains(trimmed) || $0.url.localizedStandardContains(trimmed) || $0.host.localizedStandardContains(trimmed) }
      .sorted { $0.addedAt == $1.addedAt ? $0.url < $1.url : $0.addedAt > $1.addedAt }
  }
}

nonisolated public enum ReadingListLoad: Hashable, Sendable {
  case loading
  case loaded([ReadingListEntry])
  case failed

  public static func fetch(from source: any LibrarySource, limit: Int) async -> ReadingListLoad {
    do {
      return .loaded(try await source.readingList(unreadOnly: false, limit: limit))
    } catch {
      return .failed
    }
  }

  public var entries: [ReadingListEntry]? {
    if case .loaded(let entries) = self { return entries }
    return nil
  }

  public func applying(_ edit: ReadingListEdit) -> ReadingListLoad {
    guard case .loaded(let entries) = self else { return self }
    return .loaded(edit.applied(to: entries))
  }
}

nonisolated public enum ReadingListEdit: Hashable, Sendable {
  case setRead(url: String, readAt: Date?)
  case remove(url: String)

  public func applied(to entries: [ReadingListEntry]) -> [ReadingListEntry] {
    switch self {
    case .setRead(let url, let readAt):
      return entries.map { entry in
        guard entry.url == url else { return entry }
        var changed = entry
        changed.readAt = readAt
        return changed
      }
    case .remove(let url):
      return entries.filter { $0.url != url }
    }
  }

  public func save(to source: any LibrarySource) async throws {
    switch self {
    case .setRead(let url, let readAt):
      try await source.markReadingListItem(url: url, read: readAt != nil)
    case .remove(let url):
      try await source.removeFromReadingList(urls: [url])
    }
  }

  public func commit(to source: any LibrarySource, limit: Int) async -> ReadingListLoad? {
    do {
      try await save(to: source)
      return nil
    } catch {
      return await ReadingListLoad.fetch(from: source, limit: limit)
    }
  }

  public var failureTitle: String {
    switch self {
    case .setRead(_, let readAt):
      readAt == nil ? String(localized: "Couldn’t Mark as Unread") : String(localized: "Couldn’t Mark as Read")
    case .remove:
      String(localized: "Couldn’t Remove Page")
    }
  }
}
