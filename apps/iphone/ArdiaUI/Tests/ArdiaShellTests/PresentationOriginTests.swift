import ArdiaDesign
import Testing
@testable import ArdiaShell

struct PresentationOriginTests {
  let model = AppModel(core: PreviewCoreServices.demo(), signer: SignedWith(key: "secret"), toastClock: ManualClock())

  @Test func `a sheet keeps its source until it has finished dismissing`() {
    model.present(.pageMenu, from: .pageMenu)
    #expect(model.presentationSource(for: .sheet(.pageMenu)) == .pageMenu)
    model.send(.dismissSheet)
    #expect(model.presentationSource(for: .sheet(.pageMenu)) == .pageMenu)
    model.send(.sheetDismissed)
    #expect(model.presentationSource(for: .sheet(.pageMenu)) == nil)
    model.send(.present(.pageMenu))
    #expect(model.presentationSource(for: .sheet(.pageMenu)) == nil)
  }

  @Test func `a queued cover keeps its source through the sheet in front`() {
    model.present(.pageMenu, from: .pageMenu)
    model.present(.reader, from: .reader)
    #expect(model.shell.sheet == nil)
    #expect(model.presentationSource(for: .sheet(.pageMenu)) == nil)
    model.send(.sheetDismissed)
    #expect(model.shell.cover == .reader)
    #expect(model.presentationSource(for: .cover(.reader)) == .reader)
    model.send(.dismissCover)
    model.send(.coverDismissed)
    #expect(model.presentationSource(for: .cover(.reader)) == nil)
  }

  @Test func `closing search resets the closing flag for the next session`() {
    model.send(.openSearch(SearchSession(anchor: .startPlus, incognito: false)))
    _ = model.beginSearchClose()
    model.send(.closeSearch)
    #expect(!model.isSearchClosing)
  }

  @Test func `reopening the same search while it closes keeps it open and the next close still finishes`() {
    let session = SearchSession(anchor: nil, query: "cats", incognito: false)
    model.send(.openSearch(session))
    let stale = model.beginSearchClose()
    model.send(.openSearch(session))
    #expect(!model.isSearchClosing)
    #expect(model.searchEpoch != stale)
    model.finishSearchClose(stale)
    #expect(model.shell.search == session)
    let current = model.beginSearchClose()
    model.finishSearchClose(stale)
    #expect(model.shell.search == session)
    #expect(model.isSearchClosing)
    model.finishSearchClose(current)
    #expect(model.shell.search == nil)
    #expect(!model.isSearchClosing)
  }

  @Test func `a close cut short by another event cannot finish a later search`() {
    model.send(.openSearch(SearchSession(anchor: .startPlus, incognito: false)))
    let stale = model.beginSearchClose()
    model.send(.dismissAll)
    #expect(!model.isSearchClosing)
    let next = SearchSession(anchor: nil, query: "dogs", incognito: false)
    model.send(.openSearch(next))
    let current = model.beginSearchClose()
    #expect(current != stale)
    model.finishSearchClose(stale)
    #expect(model.shell.search == next)
    #expect(model.isSearchClosing)
    model.finishSearchClose(current)
    #expect(model.shell.search == nil)
  }

  @Test func `a close that finishes for its own search hands back`() {
    model.send(.openSearch(SearchSession(anchor: .startPlus, incognito: false)))
    let epoch = model.beginSearchClose()
    model.finishSearchClose(epoch)
    #expect(model.shell.search == nil)
    #expect(!model.isSearchClosing)
  }
}
