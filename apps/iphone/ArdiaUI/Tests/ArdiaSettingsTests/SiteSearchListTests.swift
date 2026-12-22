import ArdiaShell
import Foundation
import Synchronization
import Testing
@testable import ArdiaSettings

nonisolated final class SiteSearchOmnibox: OmniboxServices {
  struct Saved: Hashable, Sendable {
    var id: String?
    var name: String
    var keyword: String
    var url: String
  }

  private let stored: Mutex<[OmniboxSiteSearch]>
  private let saves = Mutex<[Saved]>([])
  let failsWrites: Bool

  func replaceStored(_ searches: [OmniboxSiteSearch]) { stored.withLock { $0 = searches } }

  init(_ searches: [OmniboxSiteSearch] = [], failsWrites: Bool = false) {
    stored = Mutex(searches)
    self.failsWrites = failsWrites
  }

  var saved: [Saved] { saves.withLock { $0 } }

  var remoteSuggestionsEnabled: Bool { false }
  func classify(_ text: String) -> OmniboxInput { .search(text) }
  func resolve(_ text: String) -> String { "" }
  func currentEngine() -> OmniboxEngine { OmniboxEngine(id: "example", name: "Example") }
  func remoteRequest(_ query: String) -> String? { nil }
  func remoteAnswered(_ request: String, status: Int) {}
  func parseRemote(_ body: Data) -> OmniboxRemote { .none }
  func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult { .empty }
  func idle(limit: Int) async -> OmniboxIdle { .empty }
  func forgetSearch(_ query: String) async throws(CoreError) {}

  func siteSearches() -> [OmniboxSiteSearch] { stored.withLock { $0 } }

  func saveSiteSearch(id: String?, name: String, keyword: String, url: String, brandColor: String) throws(CoreError) -> OmniboxSiteSearchSave {
    if failsWrites { throw .storage(code: .busy) }
    saves.withLock { $0.append(Saved(id: id, name: name, keyword: keyword, url: url)) }
    guard url.contains("%s") else { return .refused("Include %s where the search terms go.") }
    return stored.withLock { sites in
      if sites.contains(where: { $0.keyword == keyword && $0.id != id }) { return .refused("“\(keyword)” is already used.") }
      let host = URLComponents(string: url)?.host ?? ""
      if let id {
        guard let at = sites.firstIndex(where: { $0.id == id }) else { return .refused("That site search no longer exists.") }
        sites[at] = OmniboxSiteSearch(id: id, name: name, keyword: keyword, url: url, host: host)
        return .saved(sites[at])
      }
      let site = OmniboxSiteSearch(id: "site-\(sites.count + 1)", name: name, keyword: keyword, url: url, host: host)
      sites.append(site)
      return .saved(site)
    }
  }

  func removeSiteSearch(id: String) throws(CoreError) -> Bool {
    if failsWrites { throw .storage(code: .busy) }
    return stored.withLock { sites in
      let before = sites.count
      sites.removeAll { $0.id == id }
      return sites.count != before
    }
  }
}

struct SiteSearchListTests {
  static let youtube = OmniboxSiteSearch(id: "yt", name: "YouTube", keyword: "yt", url: "https://youtube.com/results?search_query=%s", host: "youtube.com")
  static let maps = OmniboxSiteSearch(id: "maps", name: "Maps", keyword: "m", url: "https://maps.example/?q=%s", host: "maps.example")

  @Test func `the list loads saved site searches on creation`() {
    let list = SiteSearchList(omnibox: SiteSearchOmnibox([Self.youtube, Self.maps]))
    #expect(list.isAvailable)
    #expect(list.searches.map(\.keyword) == ["yt", "m"])
  }

  @Test func `adding a site search trims the fields and reloads the list`() {
    let omnibox = SiteSearchOmnibox()
    let list = SiteSearchList(omnibox: omnibox)
    let draft = SiteSearchDraft(name: "  Docs ", keyword: " d ", url: " https://docs.example/?q=%s ")
    #expect(draft.isNew)
    #expect(draft.canSave)
    #expect(list.save(draft) == nil)
    #expect(omnibox.saved == [SiteSearchOmnibox.Saved(id: nil, name: "Docs", keyword: "d", url: "https://docs.example/?q=%s")])
    #expect(list.searches.map(\.name) == ["Docs"])
    #expect(list.searches.first?.host == "docs.example")
  }

  @Test func `a refused save returns the core's message and keeps the list`() {
    let list = SiteSearchList(omnibox: SiteSearchOmnibox([Self.youtube]))
    let message = list.save(SiteSearchDraft(name: "Tube", keyword: "yt", url: "https://tube.example/?q=%s"))
    #expect(message == "“yt” is already used.")
    #expect(list.searches == [Self.youtube])
    #expect(list.save(SiteSearchDraft(name: "Bad", keyword: "b", url: "https://bad.example/")) == "Include %s where the search terms go.")
  }

  @Test func `editing keeps the id and replaces the saved fields`() {
    let omnibox = SiteSearchOmnibox([Self.youtube])
    let list = SiteSearchList(omnibox: omnibox)
    var draft = SiteSearchDraft(editing: Self.youtube)
    #expect(!draft.isNew)
    #expect(draft.id == "yt")
    draft.name = "YouTube Music"
    draft.url = "https://music.youtube.com/search?q=%s"
    #expect(list.save(draft) == nil)
    #expect(omnibox.saved.first?.id == "yt")
    #expect(list.searches.map(\.name) == ["YouTube Music"])
    #expect(list.searches.first?.host == "music.youtube.com")
  }

  @Test func `blank fields never reach the core`() {
    let omnibox = SiteSearchOmnibox()
    let list = SiteSearchList(omnibox: omnibox)
    let draft = SiteSearchDraft(name: "Docs", keyword: "   ", url: "https://docs.example/?q=%s")
    #expect(!draft.canSave)
    #expect(list.save(draft) == nil)
    #expect(omnibox.saved.isEmpty)
    #expect(SiteSearchDraft().id == SiteSearchDraft.newID)
  }

  @Test func `removing by swipe deletes the right rows`() {
    let list = SiteSearchList(omnibox: SiteSearchOmnibox([Self.youtube, Self.maps]))
    list.remove(at: IndexSet(integer: 1))
    #expect(list.searches == [Self.youtube])
    #expect(list.remove(id: "yt"))
    #expect(list.searches.isEmpty)
    #expect(!list.remove(id: "yt"))
    list.remove(at: IndexSet(integer: 4))
    #expect(list.failure == nil)
  }

  @Test func `storage failures surface friendly copy`() {
    let list = SiteSearchList(omnibox: SiteSearchOmnibox([Self.youtube], failsWrites: true))
    #expect(list.save(SiteSearchDraft(name: "Docs", keyword: "d", url: "https://docs.example/?q=%s")) == SiteSearchCopy.couldNotSave)
    #expect(!list.remove(id: "yt"))
    #expect(list.failure == SiteSearchCopy.couldNotRemove)
    #expect(list.searches == [Self.youtube])
  }

  @Test func `without an omnibox the page explains site searches are unavailable`() {
    let list = SiteSearchList(omnibox: nil)
    #expect(!list.isAvailable)
    #expect(list.searches.isEmpty)
    #expect(list.save(SiteSearchDraft(name: "Docs", keyword: "d", url: "https://docs.example/?q=%s")) == OmniboxSiteSearchCopy.unavailable)
    #expect(!list.remove(id: "yt"))
  }

  @Test func `the search pane summary counts saved site searches`() {
    #expect(SiteSearchCopy.summary(0) == "None")
    #expect(SiteSearchCopy.summary(3) == 3.formatted())
  }

  @Test func `a list opened before the runtime is ready fills in once the core resyncs`() async {
    let omnibox = SiteSearchOmnibox()
    let list = SiteSearchList(omnibox: omnibox)
    #expect(list.searches.isEmpty)
    omnibox.replaceStored([Self.youtube])
    let (events, continuation) = AsyncStream.makeStream(of: CoreEvent.self)
    continuation.yield(.historyChanged)
    continuation.finish()
    await list.follow(events)
    #expect(list.searches.isEmpty)
    let (resync, resyncing) = AsyncStream.makeStream(of: CoreEvent.self)
    resyncing.yield(.resync)
    resyncing.finish()
    await list.follow(resync)
    #expect(list.searches == [Self.youtube])
    omnibox.replaceStored([Self.youtube, Self.maps])
    let (changed, changing) = AsyncStream.makeStream(of: CoreEvent.self)
    changing.yield(.settingsChanged)
    changing.finish()
    await list.follow(changed)
    #expect(list.searches.map(\.keyword) == ["yt", "m"])
  }

  @Test func `only resync and settings changes reload site searches`() {
    #expect(SiteSearchList.reloads(on: .resync))
    #expect(SiteSearchList.reloads(on: .settingsChanged))
    #expect(!SiteSearchList.reloads(on: .historyChanged))
    #expect(!SiteSearchList.reloads(on: .tabsChanged(revision: 3)))
  }
}
