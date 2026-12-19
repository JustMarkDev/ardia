import ArdiaCoreKit
import ArdiaLibrary
import Testing
@testable import ArdiaRuntime

@Suite struct SpacesMappingTests {
  private func tab(_ key: String) -> ViewPinnedTab {
    ViewPinnedTab(key: key, title: key, url: "https://\(key).example/", icon: nil)
  }

  private func bookmark(_ key: String, children: [ViewBookmark]? = nil) -> ViewBookmark {
    ViewBookmark(key: key, title: key, url: children == nil ? "https://\(key).example/" : nil, added: 0, root: .bar, children: children)
  }

  private func profile(_ id: String, pinned: ViewPinned, bookmarks: [ViewBookmark], isDefault: Bool) -> ViewProfile {
    ViewProfile(
      syncId: id, name: id, color: nil, icon: nil, isDefault: isDefault, theme: nil, sendTargets: [],
      deviceTabs: [ViewDeviceTabs(deviceId: "mac", deviceName: "Mac", kind: .mac, tabs: [ViewTab(url: "https://open.example/", title: "Open")], lastSeen: 1_700_000_000_000)],
      pinned: pinned, bookmarks: bookmarks, history: [], loginsOwner: id)
  }

  @Test("Every Space shows its tiles, pinned groups and bookmark folders from the Mac")
  func everySpaceShowsItsOwnTree() {
    let home = profile(
      "home",
      pinned: ViewPinned(
        tiles: [ViewPinnedTile(tab: tab("tile"), folder: nil), ViewPinnedTile(tab: tab("box"), folder: [tab("inbox")])],
        sections: [
          .tab(tab("loose")),
          .group(ViewPinnedGroup(key: "g", name: "Projects", icon: nil, color: nil, items: [
            .tab(tab("deep")),
            .group(ViewPinnedGroup(key: "g2", name: "Old", icon: nil, color: nil, items: [.tab(tab("deeper"))])),
          ])),
        ]),
      bookmarks: [bookmark("bar"), bookmark("folder", children: [bookmark("inner"), bookmark("sub", children: [bookmark("leaf")])])],
      isDefault: true)
    let work = profile("work", pinned: ViewPinned(tiles: [], sections: []), bookmarks: [bookmark("work")], isDefault: false)
    let view = SyncView(devices: [], profiles: [home, work], logins: [], loginsTruncated: false, search: nil, look: nil)

    let state = ViewMapping.spaces(view: view, health: .ok(syncedAtMs: nil), currentSpace: nil)
    #expect(state.currentId == "home")
    #expect(state.pages.map { $0.id } == ["home", "work"])
    let page = state.pages[0]
    #expect(page.pinned.map { $0.url } == ["https://tile.example/"])
    #expect(page.folders.map { $0.links.map { $0.url } } == [["https://inbox.example/"]])
    #expect(page.devices.first?.links.map { $0.url } == ["https://open.example/"])

    let pinned = page.pinnedRows(open: ["pinned/group-g", "pinned/group-g/group-g2"])
    #expect(pinned.map { $0.node.title } == ["tile", "loose", "Projects", "deep", "Old", "deeper"])
    #expect(pinned.map { $0.depth } == [0, 0, 0, 1, 1, 2])
    #expect(pinned.last?.node.link?.url == "https://deeper.example/")

    let bookmarks = page.bookmarkRows(open: ["bookmarks/folder", "bookmarks/folder/sub"])
    #expect(bookmarks.map { $0.node.title } == ["bar", "folder", "inner", "sub", "leaf"])
    #expect(bookmarks.map { $0.depth } == [0, 0, 1, 1, 2])
    #expect(page.bookmarkRows(open: []).map { $0.node.title } == ["bar", "folder"])

    #expect(state.pages[1].bookmarks.map { $0.title } == ["work"])
    #expect(state.pages[1].pinnedTabs.isEmpty)
  }

  @Test("Spaces stay hidden until sync is on")
  func syncOffShowsNoSpaces() {
    #expect(ViewMapping.spaces(view: nil, health: .off, currentSpace: nil) == SpacesState(sync: .off))
  }
}
