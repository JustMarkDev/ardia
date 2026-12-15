import ArdiaShell
import Foundation
import Synchronization
import Testing
@testable import ArdiaStart

nonisolated final class FakeShelfSource: StartShelfSource {
  private let state: Mutex<(items: [StartSection: [StartShelfItem]], asked: [StartSection], read: [String])>

  init(_ items: [StartSection: [StartShelfItem]]) {
    state = Mutex((items: items, asked: [], read: []))
  }

  var asked: [StartSection] { state.withLock { $0.asked } }
  var read: [String] { state.withLock { $0.read } }

  func items(for section: StartSection, limit: Int) async -> [StartShelfItem] {
    state.withLock { state in
      state.asked.append(section)
      return Array((state.items[section] ?? []).prefix(limit))
    }
  }

  func markRead(url: String) async {
    state.withLock { $0.read.append(url) }
  }
}

struct StartShelfTests {
  func item(_ id: String) -> StartShelfItem {
    StartShelfItem(id: id, url: "https://\(id).example/", title: id.capitalized, host: "\(id).example")
  }

  @Test func `only sections with something in them take room`() {
    let items: [StartSection: [StartShelfItem]] = [.readingList: [item("a")], .bookmarks: [], .history: [item("h")]]
    #expect(StartShelfLayout.shown([.readingList, .bookmarks, .history], items: items) == [.readingList, .history])
    #expect(StartShelfLayout.shown([.bookmarks], items: items).isEmpty)
    #expect(StartShelfLayout.shown([], items: items).isEmpty)
  }

  @Test func `the mark keeps at least its floor above the shelves`() {
    #expect(StartShelfLayout.markHeight(available: 200) == StartShelfLayout.markFloor)
    #expect(StartShelfLayout.markHeight(available: 800) == 400)
  }

  @Test func `loading asks only for the wanted sections`() async {
    let source = FakeShelfSource([.readingList: [item("a"), item("b")], .history: [item("h")]])
    let model = StartShelfModel()
    await model.load(from: source, sections: [.readingList, .bookmarks])
    #expect(source.asked == [.readingList, .bookmarks])
    #expect(model.items[.readingList]?.map(\.id) == ["a", "b"])
    #expect(model.shown([.readingList, .bookmarks, .history]) == [.readingList])
  }

  @Test func `incognito and searching clear the shelves`() async {
    let source = FakeShelfSource([.bookmarks: [item("b")]])
    let model = StartShelfModel()
    let preferences = StartPreferences(shown: Set(StartSection.allCases))
    await model.load(from: source, sections: preferences.visibleSections(incognito: false, searching: false))
    #expect(model.shown(StartSection.allCases) == [.bookmarks])
    await model.load(from: source, sections: preferences.visibleSections(incognito: true, searching: false))
    #expect(model.items.isEmpty)
    await model.load(from: nil, sections: [.bookmarks])
    #expect(model.items.isEmpty)
  }

  @Test func `each shelf asks for a small number of items`() {
    #expect(StartSection.readingList.limit == 8)
    #expect(StartSection.bookmarks.limit == 8)
    #expect(StartSection.history.limit == 5)
    #expect(StartSection.readingList.systemImage == "eyeglasses")
  }
}
