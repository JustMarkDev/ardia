import ArdiaDesign
import Testing
@testable import ArdiaLibrary

@Suite struct SpaceTreeTests {
  private func link(_ id: String) -> SpaceNode {
    SpaceNode(link: SpaceLink(id: id, url: "https://\(id).example/", title: id, host: "\(id).example"))
  }

  private var tree: [SpaceNode] {
    [
      link("a"),
      SpaceNode(id: "g", title: "Group", children: [link("b"), SpaceNode(id: "n", title: "", children: [link("c")])]),
    ]
  }

  @Test func closedGroupsHideTheirItems() {
    let rows = SpaceTreeRow.rows(tree, open: [])
    #expect(rows.map(\.id) == ["/a", "/g"])
    #expect(rows.map(\.isOpen) == [false, false])
  }

  @Test func openGroupsListNestedItemsOneLevelDeeper() {
    let rows = SpaceTreeRow.rows(tree, open: ["/g", "/g/n"])
    #expect(rows.map(\.id) == ["/a", "/g", "/g/b", "/g/n", "/g/n/c"])
    #expect(rows.map(\.depth) == [0, 0, 1, 1, 2])
    #expect(rows[3].node.displayTitle == "Untitled Folder")
  }

  @Test func aNestedFolderStaysClosedWhileItsParentIsClosed() {
    let rows = SpaceTreeRow.rows(tree, open: ["/g/n"])
    #expect(rows.map(\.id) == ["/a", "/g"])
  }

  @Test func depthStopsAtTheLimit() {
    var node = link("leaf")
    for level in 0..<(SpaceNode.mostDepth + 4) { node = SpaceNode(id: "g\(level)", title: "G", children: [node]) }
    var open: Set<String> = []
    var path = ""
    var current: SpaceNode? = node
    while let group = current, group.isGroup {
      path += "/\(group.id)"
      open.insert(path)
      current = group.children.first
    }
    let rows = SpaceTreeRow.rows([node], open: open)
    #expect(rows.count == SpaceNode.mostDepth)
    #expect(rows.allSatisfy { $0.node.isGroup })
  }

  @Test func pinnedRowsKeepTilesFirstAndBookmarksSeparate() {
    let tile = SpaceLink(id: "t", url: "https://t.example/", title: "T", host: "t.example")
    let page = SpacePage(id: "p", name: "P", look: .defaultLook, pinned: [tile], pinnedTabs: tree, bookmarks: [link("bm")])
    #expect(page.pinnedRows(open: ["pinned/g"]).map(\.id) == ["tile/t", "pinned/a", "pinned/g", "pinned/g/b", "pinned/g/n"])
    #expect(page.bookmarkRows(open: []).map(\.id) == ["bookmarks/bm"])
    #expect(!page.isEmpty)
    #expect(SpacePage(id: "e", name: "E", look: .defaultLook).isEmpty)
    #expect(!SpacePage(id: "b", name: "B", look: .defaultLook, bookmarks: [link("x")]).isEmpty)
  }
}
