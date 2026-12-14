import ArdiaDesign
import Observation
import Testing
@testable import ArdiaShell

@MainActor
@Observable
private final class FakeSpaceDirectory: SpaceDirectory {
  var spaces: [SpaceEntry]
  var currentSpaceID: String?
  var assigned: [String: String]
  private(set) var scopeReads = 0

  init(spaces: [String], current: String?, assigned: [String: String] = [:]) {
    self.spaces = spaces.map { SpaceEntry(id: $0, name: $0, look: SpaceLook(preset: .blue)) }
    self.currentSpaceID = current
    self.assigned = assigned
  }

  func scope(for tabs: [CoreTab]) -> SpaceScope {
    scopeReads += 1
    guard spaces.count > 1 else { return .unsplit }
    return SpaceScope(current: currentSpaceID, defaultId: spaces.first?.id, known: spaces.map(\.id), assigned: assigned)
  }

  func selectSpace(id: String) { currentSpaceID = id }
}

@MainActor
@Suite struct SpaceDirectoryTests {
  static func tab(_ id: String, space: String? = nil, isPrivate: Bool = false) -> CoreTab {
    CoreTab(id: id, url: "https://\(id).example", title: id, isPrivate: isPrivate, spaceId: space, lastActiveMs: 1)
  }

  static let snapshot = CoreTabsSnapshot(
    revision: 1,
    tabs: [tab("loose"), tab("w", space: "work"), tab("h", space: "home"), tab("p", isPrivate: true)],
    selectedId: nil
  )

  @Test func `a tab with no Space follows the deck into the default Space even when sync lists it second`() {
    let directory = FakeSpaceDirectory(spaces: ["work", "home"], current: "home", assigned: ["loose": "home"])
    #expect(directory.tabs(in: Self.snapshot, incognito: false).map(\.id) == ["loose", "h"])
    directory.selectSpace(id: "work")
    #expect(directory.tabs(in: Self.snapshot, incognito: false).map(\.id) == ["w"])
  }

  @Test func `the directory is read once per filter, and private tabs only show on the private side`() {
    let directory = FakeSpaceDirectory(spaces: ["work", "home"], current: "work")
    #expect(directory.tabs(in: Self.snapshot, incognito: false).map(\.id) == ["loose", "w"])
    #expect(directory.scopeReads == 1)
    #expect(directory.tabs(in: Self.snapshot, incognito: true).map(\.id) == ["p"])
  }

  @Test func `with one Space every normal tab is listed`() {
    let directory = FakeSpaceDirectory(spaces: ["home"], current: "home")
    #expect(directory.tabs(in: Self.snapshot, incognito: false).map(\.id) == ["loose", "w", "h"])
  }
}
