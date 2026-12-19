import ArdiaDesign
import CoreGraphics
import Foundation

public enum LibraryDemo {
  public static func store(arguments: [String], now: Date = Date()) -> LibraryStore {
    guard let flag = arguments.firstIndex(of: "-ArdiaLibrary"), arguments.indices.contains(flag + 1) else {
      return LibraryStore(source: PreviewLibrarySource())
    }
    let steps = Set(arguments[flag + 1].lowercased().split(separator: ",").map(String.init))
    if steps.contains("empty") {
      return LibraryStore(source: PreviewLibrarySource(spaces: SpacesState(sync: steps.contains("sync") ? .on(attention: nil) : .off)))
    }
    return LibraryStore(source: source(now: now, syncOff: steps.contains("nosync")))
  }

  static func demoPDF(named name: String) -> URL? {
    let url = FileManager.default.temporaryDirectory.appending(path: name)
    if FileManager.default.fileExists(atPath: url.path(percentEncoded: false)) { return url }
    var page = CGRect(x: 0, y: 0, width: 300, height: 420)
    guard let context = CGContext(url as CFURL, mediaBox: &page, nil) else { return nil }
    context.beginPDFPage(nil)
    context.setFillColor(CGColor(red: 0.71, green: 0.36, blue: 0.45, alpha: 1))
    context.fill(CGRect(x: 24, y: 300, width: 252, height: 96))
    context.setFillColor(CGColor(gray: 0.85, alpha: 1))
    for row in 0..<4 {
      context.fill(CGRect(x: 24, y: 240 - CGFloat(row) * 36, width: row.isMultiple(of: 2) ? 252 : 180, height: 14))
    }
    context.endPDFPage()
    context.closePDF()
    return url
  }

  static func source(now: Date, syncOff: Bool) -> PreviewLibrarySource {
    let hour: TimeInterval = 3_600
    let sites: [(String, String)] = [
      ("https://developer.apple.com/documentation/swiftui", "SwiftUI | Apple Developer Documentation"),
      ("https://en.wikipedia.org/wiki/Liquid_crystal", "Liquid crystal - Wikipedia"),
      ("https://news.ycombinator.com/", "Hacker News"),
      ("https://www.nytimes.com/section/technology", "Technology - The New York Times"),
      ("https://github.com/ardia/ardia", "ardia/ardia: A calmer browser"),
      ("https://www.theverge.com/", "The Verge"),
      ("https://www.swift.org/blog/", "Blog - Swift.org"),
      ("https://www.bonappetit.com/recipes", "Recipes | Bon Appétit"),
      ("https://maps.apple.com/?q=coffee", "Coffee near me - Maps"),
      ("https://www.nature.com/news", "Latest science news | Nature"),
    ]
    func host(_ url: String) -> String { URL(string: url)?.host()?.replacing("www.", with: "") ?? "" }
    let offsets: [TimeInterval] = [0.4, 1.5, 3, 20, 26, 50, 74, 120, 200, 420]
    let archived = sites.enumerated().map { index, site in
      ArchivedTab(id: "archived-\(index)", url: site.0, title: site.1, host: host(site.0), archivedAt: now.addingTimeInterval(-offsets[index] * hour))
    }
    let visits = sites.enumerated().map { index, site in
      HistoryVisit(id: "visit-\(index)", url: site.0, title: site.1, host: host(site.0), visitedAt: now.addingTimeInterval(-offsets[index] * hour * 0.8), fromThisDevice: index % 3 != 1)
    }
    let bookmarks = [
      BookmarkNode(id: "folder-design", parentId: nil, title: "Design", url: nil, childCount: 3),
      BookmarkNode(id: "folder-reading", parentId: nil, title: "Reading List", url: nil, childCount: 2),
      BookmarkNode(id: "bm-0", parentId: nil, title: sites[0].1, url: sites[0].0, host: host(sites[0].0)),
      BookmarkNode(id: "bm-1", parentId: nil, title: sites[4].1, url: sites[4].0, host: host(sites[4].0)),
      BookmarkNode(id: "bm-2", parentId: nil, title: sites[6].1, url: sites[6].0, host: host(sites[6].0)),
      BookmarkNode(id: "bm-3", parentId: "folder-design", title: "Human Interface Guidelines", url: "https://developer.apple.com/design/human-interface-guidelines", host: "developer.apple.com"),
      BookmarkNode(id: "bm-4", parentId: "folder-design", title: "Figma", url: "https://www.figma.com/", host: "figma.com"),
      BookmarkNode(id: "bm-5", parentId: "folder-design", title: "SF Symbols", url: "https://developer.apple.com/sf-symbols/", host: "developer.apple.com"),
      BookmarkNode(id: "bm-6", parentId: "folder-reading", title: sites[1].1, url: sites[1].0, host: host(sites[1].0)),
      BookmarkNode(id: "bm-7", parentId: "folder-reading", title: sites[9].1, url: sites[9].0, host: host(sites[9].0)),
    ]
    let readingList = [6, 1, 9, 3].enumerated().map { order, index in
      ReadingListEntry(
        url: sites[index].0, title: sites[index].1, host: host(sites[index].0), addedAt: now.addingTimeInterval(-Double(order + 1) * 5 * hour),
        readAt: order == 3 ? now.addingTimeInterval(-hour) : nil)
    }
    let downloads = [
      DownloadItem(id: "dl-0", fileName: "Ardia-Design-Review.pdf", mimeType: "application/pdf", expectedBytes: 8_400_000, receivedBytes: 5_100_000, state: .running, startedAt: now.addingTimeInterval(-40)),
      DownloadItem(id: "dl-1", fileName: "holiday-photos.zip", expectedBytes: 240_000_000, receivedBytes: 12_000_000, state: .failed, failure: "Network connection lost", startedAt: now.addingTimeInterval(-hour)),
      DownloadItem(id: "dl-2", fileName: "boarding-pass.pdf", mimeType: "application/pdf", expectedBytes: 182_000, receivedBytes: 182_000, state: .finished, startedAt: now.addingTimeInterval(-3 * hour), finishedAt: now.addingTimeInterval(-3 * hour), fileURL: demoPDF(named: "boarding-pass.pdf")),
      DownloadItem(id: "dl-3", fileName: "IMG_2041.heic", mimeType: "image/heic", expectedBytes: 2_900_000, receivedBytes: 2_900_000, state: .finished, startedAt: now.addingTimeInterval(-28 * hour), finishedAt: now.addingTimeInterval(-28 * hour)),
    ]
    let links = sites.enumerated().map { index, site in SpaceLink(id: "link-\(index)", url: site.0, title: site.1, host: host(site.0)) }
    let pages = [
      SpacePage(
        id: "home", name: "Home", symbol: "house", look: SpaceLook(preset: .blue),
        pinned: Array(links.prefix(3)),
        folders: [SpaceFolder(id: "f-1", title: "Trip to Lisbon", links: [links[8], links[7]])],
        pinnedTabs: [
          SpaceNode(link: links[5]),
          SpaceNode(id: "g-1", title: "Projects", children: [
            SpaceNode(link: links[6]),
            SpaceNode(id: "g-2", title: "Archive", children: [SpaceNode(link: links[9])]),
          ]),
        ],
        bookmarks: [
          SpaceNode(id: "b-1", title: "Design", children: [
            SpaceNode(link: SpaceLink(id: "b-2", url: "https://developer.apple.com/design/human-interface-guidelines", title: "Human Interface Guidelines", host: "developer.apple.com")),
            SpaceNode(id: "b-3", title: "Type", children: [SpaceNode(link: SpaceLink(id: "b-4", url: "https://developer.apple.com/sf-symbols/", title: "SF Symbols", host: "developer.apple.com"))]),
          ]),
          SpaceNode(link: links[1]),
        ],
        devices: [SpaceDevice(id: "mac", name: "Luke’s MacBook Pro", kind: .laptop, links: links + links.prefix(2).map { SpaceLink(id: $0.id + "-b", url: $0.url, title: $0.title, host: $0.host) }, lastSeen: now.addingTimeInterval(-120))]
      ),
      SpacePage(id: "work", name: "Work", symbol: "briefcase", look: SpaceLook(preset: .orange), pinned: [links[4]], devices: [
        SpaceDevice(id: "mac-w", name: "Luke’s MacBook Pro", kind: .laptop, links: [links[0], links[6]], lastSeen: now.addingTimeInterval(-120)),
        SpaceDevice(id: "studio-w", name: "Studio iMac", kind: .desktop, links: [links[3], links[9]], lastSeen: now.addingTimeInterval(-3 * hour)),
        SpaceDevice(id: "phone-w", name: "Luke’s iPhone", kind: .phone, links: [links[2]], lastSeen: now.addingTimeInterval(-hour)),
      ]),
      SpacePage(id: "reading", name: "Reading", symbol: "book", look: SpaceLook(preset: .green)),
    ]
    return PreviewLibrarySource(
      archived: archived,
      visits: visits,
      bookmarks: bookmarks,
      readingList: readingList,
      downloads: downloads,
      spaces: syncOff ? SpacesState(sync: .off) : SpacesState(sync: .on(attention: nil), pages: pages, currentId: "home")
    )
  }
}
