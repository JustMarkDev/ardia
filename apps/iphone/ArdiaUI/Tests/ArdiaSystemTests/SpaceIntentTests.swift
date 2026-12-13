import ArdiaShell
@testable import ArdiaSystem
import Foundation
import Testing

@testable import ArdiaIntegration

struct SpaceIntentTests {
  @Test func spacesWithUnsafeIDsOrSymbolsAreCleaned() {
    #expect(IntentSpace(id: "../etc", name: "Bad", symbol: nil) == nil)
    #expect(IntentSpace(id: String(repeating: "a", count: 500), name: "Long", symbol: nil) == nil)
    let blank = IntentSpace(id: "work", name: " \n ", symbol: "briefcase.fill")
    #expect(blank?.name == "Space")
    #expect(blank?.symbol == "briefcase.fill")
    #expect(IntentSpace(id: "home", name: "Home", symbol: "house fill")?.symbol == nil)
    #expect(IntentSpace(id: "home", name: "Home", symbol: "hous\u{0435}")?.symbol == nil)
  }

  @Test func matchingIgnoresCaseAndReturnsAllForBlank() throws {
    let spaces = try ["Work", "Home", "Side Projects"].enumerated().map { try #require(IntentSpace(id: "s\($0.offset)", name: $0.element, symbol: nil)) }
    #expect(IntentSpace.matching("proj", in: spaces).map(\.name) == ["Side Projects"])
    #expect(IntentSpace.matching("  ", in: spaces).count == 3)
    #expect(IntentSpace.matching("school", in: spaces).isEmpty)
  }

  @Test func onlyKnownSpacesResolveAndShow() throws {
    let core = PreviewCoreServices(tabs: [], selectedId: nil)
    let model = AppModel(core: core)
    let key = try #require(LinkKey.generate())
    let integration = SystemIntegration(model: model, signer: AppLinkSigner(key: key), indexesSpotlight: false, tabsIndexed: {})
    let work = try #require(IntentSpace(id: "work", name: "Work", symbol: "briefcase"))
    let home = try #require(IntentSpace(id: "home", name: "Home", symbol: nil))
    #expect(IntentSpace.known(["home", "gone", "../x", "home"], in: [work, home]).map(\.id) == ["home"])
    var shown: [String] = []
    var tabsShown = 0
    integration.spaceHooks = SpaceHooks(spaces: { [work, home] }, current: { "home" }, select: { shown.append($0); return true }, showTabs: { tabsShown += 1 })
    #expect(throws: IntentFailure.spaceGone) { try integration.show(spaceID: "gone") }
    #expect(throws: IntentFailure.spaceGone) { try integration.show(spaceID: "../work") }
    try integration.show(spaceID: "work")
    #expect(shown == ["work"])
    #expect(tabsShown == 1)
  }
}

struct SpaceFocusTests {
  let suite = "test.focus." + UUID().uuidString
  var hooks: SpaceHooks
  let selected: Selected
  let defaults: UserDefaults

  final class Selected {
    var ids: [String] = []
    var current = "home"
  }

  init() throws {
    defaults = try #require(UserDefaults(suiteName: suite))
    let selected = Selected()
    self.selected = selected
    let spaces = try ["home", "work"].map { try #require(IntentSpace(id: $0, name: $0, symbol: nil)) }
    hooks = SpaceHooks(
      spaces: { spaces }, current: { selected.current },
      select: { id in
        selected.ids.append(id)
        selected.current = id
        return true
      }, showTabs: {})
  }

  @Test func aFocusShowsItsSpaceThenRestoresThePreviousOne() {
    defer { defaults.removePersistentDomain(forName: suite) }
    let focus = SpaceFocus(defaults: defaults)
    focus.focusChanged(to: "work")
    focus.apply(using: hooks)
    #expect(selected.ids == ["work"])
    focus.apply(using: hooks)
    #expect(selected.ids == ["work"])
    focus.focusChanged(to: nil)
    focus.apply(using: hooks)
    #expect(selected.ids == ["work", "home"])
  }

  @Test func aSpaceThatIsGoneOrForgedIsIgnored() {
    defer { defaults.removePersistentDomain(forName: suite) }
    let focus = SpaceFocus(defaults: defaults)
    focus.focusChanged(to: "deleted")
    focus.apply(using: hooks)
    focus.focusChanged(to: "../../x")
    focus.apply(using: hooks)
    #expect(selected.ids.isEmpty)
    #expect(focus.activeSpace == "deleted")
  }
}
