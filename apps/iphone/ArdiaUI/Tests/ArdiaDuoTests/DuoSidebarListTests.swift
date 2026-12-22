import ArdiaDuo
import ArdiaShell
import Foundation
import Testing

nonisolated private final class ScopedOmnibox: OmniboxServices, SpaceIdleSource {
  private let base = PreviewOmnibox()

  var remoteSuggestionsEnabled: Bool { base.remoteSuggestionsEnabled }
  func classify(_ text: String) -> OmniboxInput { base.classify(text) }
  func resolve(_ text: String) -> String { base.resolve(text) }
  func currentEngine() -> OmniboxEngine { base.currentEngine() }
  func remoteRequest(_ query: String) -> String? { base.remoteRequest(query) }
  func remoteAnswered(_ request: String, status: Int) { base.remoteAnswered(request, status: status) }
  func parseRemote(_ body: Data) -> OmniboxRemote { base.parseRemote(body) }
  func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult { try await base.suggest(query, options: options) }
  func forgetSearch(_ query: String) async throws(CoreError) { try await base.forgetSearch(query) }

  func idle(limit: Int) async -> OmniboxIdle { Self.idle(named: "unscoped", limit: limit) }

  func idle(limit: Int, space: String?) async -> OmniboxIdle { Self.idle(named: space ?? "default", limit: limit) }

  private static func idle(named name: String, limit: Int) -> OmniboxIdle {
    OmniboxIdle(pins: Array(Array(repeating: OmniboxPin(id: name, title: name, kind: .link(url: "https://example.com/")), count: 3).prefix(limit)))
  }
}

struct DuoSidebarListTests {
  private func tab(_ id: String, isPrivate: Bool) -> CoreTab {
    CoreTab(id: id, url: "https://example.com/", title: "", isPrivate: isPrivate, lastActiveMs: 0)
  }

  @Test func `the sidebar lists the selected tab's side until the switcher picks the other one`() {
    #expect(!DuoSidebarList.incognito(chosen: nil, selected: tab("a", isPrivate: false), fallback: true))
    #expect(DuoSidebarList.incognito(chosen: nil, selected: tab("a", isPrivate: true), fallback: false))
    #expect(DuoSidebarList.incognito(chosen: nil, selected: nil, fallback: true))
    #expect(DuoSidebarList.incognito(chosen: true, selected: tab("a", isPrivate: false), fallback: false))
    #expect(!DuoSidebarList.incognito(chosen: false, selected: tab("a", isPrivate: true), fallback: true))
  }

  @Test func `pins load for the selected Space when the omnibox can scope them`() async {
    let scoped = ScopedOmnibox()
    #expect(await DuoSidebarList.idle(from: scoped, space: "work", limit: 12).pins.map(\.id) == ["work", "work", "work"])
    #expect(await DuoSidebarList.idle(from: scoped, space: nil, limit: 2).pins.map(\.id) == ["default", "default"])
  }

  @Test func `an omnibox without Space scoping still gives its pins`() async {
    let plain = PreviewOmnibox()
    let expected = await plain.idle(limit: 12).pins
    #expect(await DuoSidebarList.idle(from: plain, space: "work", limit: 12).pins == expected)
  }
}
