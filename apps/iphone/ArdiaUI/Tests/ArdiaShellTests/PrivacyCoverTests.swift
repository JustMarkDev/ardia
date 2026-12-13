import SwiftUI
import Testing
@testable import ArdiaShell

@Suite struct PrivacyCoverTests {
  let core = PreviewCoreServices.demo()

  func model() -> AppModel {
    AppModel(core: core, signer: SignedWith(key: "secret"), toastClock: ManualClock())
  }

  func openPrivatePage(in model: AppModel) throws {
    model.openPage(try core.validateExternalUrl("https://private.example/", source: .typed), isPrivate: true)
  }

  @Test func `a private page is hidden whenever the app is not active`() throws {
    let model = model()
    try openPrivatePage(in: model)
    #expect(model.shell.surface == .browsing)
    #expect(model.selectedTab?.isPrivate == true)
    #expect(!model.hidesPrivateContent(in: .active))
    #expect(model.hidesPrivateContent(in: .inactive))
    #expect(model.hidesPrivateContent(in: .background))
  }

  @Test func `a normal page stays visible in the app switcher`() throws {
    let model = model()
    model.openPage(try core.validateExternalUrl("https://example.com/", source: .typed))
    #expect(!model.hidesPrivateContent(in: .inactive))
    #expect(!model.hidesPrivateContent(in: .background))
  }

  @Test func `the deck's Incognito side and an Incognito search are hidden`() throws {
    let model = model()
    model.send(.openDeck)
    #expect(!model.hidesPrivateContent(in: .inactive))
    model.isIncognito = true
    #expect(model.hidesPrivateContent(in: .inactive))
    model.isIncognito = false
    model.send(.openSearch(SearchSession(anchor: nil, incognito: true)))
    #expect(model.hidesPrivateContent(in: .background))
  }
}
