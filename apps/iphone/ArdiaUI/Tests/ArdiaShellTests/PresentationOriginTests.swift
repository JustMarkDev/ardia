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
    model.isSearchClosing = true
    model.send(.closeSearch)
    #expect(!model.isSearchClosing)
  }
}
