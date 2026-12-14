import ArdiaShell
import Foundation

public nonisolated final class LibraryStartShelf: StartShelfSource {
  public static let mostFolderVisits = 8

  private let source: any LibrarySource

  public init(source: any LibrarySource) {
    self.source = source
  }

  public func items(for section: StartSection, limit: Int) async -> [StartShelfItem] {
    guard limit > 0 else { return [] }
    switch section {
    case .readingList:
      let entries = (try? await source.readingList(unreadOnly: true, limit: limit)) ?? []
      return entries.prefix(limit).map { StartShelfItem(id: $0.url, url: $0.url, title: $0.title, host: $0.host, date: $0.addedAt) }
    case .bookmarks:
      return await topBookmarks(limit: limit)
    case .history:
      let visits = (try? await source.recentHistory(limit: limit * 2)) ?? []
      var seen = Set<String>()
      return visits.filter { seen.insert($0.url).inserted }.prefix(limit).map {
        StartShelfItem(id: $0.id, url: $0.url, title: $0.title, host: $0.host, date: $0.visitedAt)
      }
    }
  }

  public func markRead(url: String) async {
    try? await source.markReadingListItem(url: url, read: true)
  }

  func topBookmarks(limit: Int) async -> [StartShelfItem] {
    var found: [StartShelfItem] = []
    var folders: [String?] = [nil]
    var visits = 0
    while !folders.isEmpty, found.count < limit, visits < Self.mostFolderVisits {
      let parent = folders.removeFirst()
      visits += 1
      let nodes = (try? await source.bookmarks(parent: parent)) ?? []
      for node in nodes {
        if let url = node.url {
          guard found.count < limit, !found.contains(where: { $0.url == url }) else { continue }
          found.append(StartShelfItem(id: node.id, url: url, title: node.title, host: node.host))
        } else {
          folders.append(node.id)
        }
      }
    }
    return found
  }
}
