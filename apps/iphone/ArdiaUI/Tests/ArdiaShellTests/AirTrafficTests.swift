import ArdiaDesign
import Foundation
import Testing
@testable import ArdiaShell

func freshDefaults() throws -> UserDefaults {
  let name = "ardia.tests." + UUID().uuidString
  let defaults = try #require(UserDefaults(suiteName: name))
  defaults.removePersistentDomain(forName: name)
  return defaults
}

struct AirTrafficMatcherTests {
  let matcher = SimpleAirTrafficMatcher()

  func rule(_ id: String, _ condition: AirTrafficCondition, enabled: Bool = true) -> AirTrafficRule {
    AirTrafficRule(id: id, enabled: enabled, condition: condition, target: .incognito)
  }

  @Test func `site rules take subdomains but not lookalikes`() {
    let rules = [rule("gh", .site(host: "github.com"))]
    #expect(matcher.firstMatch(in: rules, href: "https://github.com/a") == "gh")
    #expect(matcher.firstMatch(in: rules, href: "https://gist.github.com/a") == "gh")
    #expect(matcher.firstMatch(in: rules, href: "https://notgithub.com/a") == nil)
    #expect(matcher.firstMatch(in: rules, href: "https://github.com.evil.example/a") == nil)
  }

  @Test func `contains, equals and patterns match the whole link`() {
    #expect(matcher.firstMatch(in: [rule("c", .contains(text: "Docs"))], href: "https://example.com/docs/a") == "c")
    #expect(matcher.firstMatch(in: [rule("e", .equals(text: "example.com/docs"))], href: "https://www.example.com/docs/?q=1") == "e")
    #expect(matcher.firstMatch(in: [rule("e", .equals(text: "example.com/docs"))], href: "https://example.com/docs/more") == nil)
    #expect(matcher.firstMatch(in: [rule("p", .pattern(pattern: "*://*.figma.com/*"))], href: "https://www.figma.com/file/1") == "p")
    #expect(matcher.firstMatch(in: [rule("p", .pattern(pattern: "*://*.figma.com/*"))], href: "https://figma.org/") == nil)
  }

  @Test func `the first enabled valid rule wins`() {
    let rules = [
      rule("off", .anyLink, enabled: false),
      rule("broken", .site(host: "")),
      rule("site", .site(host: "example.com")),
      rule("any", .anyLink),
    ]
    #expect(matcher.firstMatch(in: rules, href: "https://example.com") == "site")
    #expect(matcher.firstMatch(in: rules, href: "https://other.org") == "any")
  }

  @Test func `only web links are routed`() {
    let rules = [rule("any", .anyLink)]
    #expect(matcher.firstMatch(in: rules, href: "mailto:a@b.c") == nil)
    #expect(matcher.firstMatch(in: rules, href: "javascript:alert(1)") == nil)
    #expect(matcher.firstMatch(in: rules, href: "not a link") == nil)
  }

  @Test func `problems explain what to fix`() {
    #expect(matcher.problem(with: .anyLink) == nil)
    #expect(matcher.problem(with: .site(host: "example.com")) == nil)
    #expect(matcher.problem(with: .site(host: "Example.com")) != nil)
    #expect(matcher.problem(with: .site(host: "https://example.com")) != nil)
    #expect(matcher.problem(with: .contains(text: "/")) != nil)
    #expect(matcher.problem(with: .pattern(pattern: " ")) != nil)
    #expect(matcher.problem(with: .equals(text: String(repeating: "a", count: 3000))) != nil)
  }

  @Test func `conditions round trip through kind and text`() {
    for condition: AirTrafficCondition in [.anyLink, .site(host: "a.com"), .pattern(pattern: "*://a.com/*"), .contains(text: "x"), .equals(text: "a.com/b")] {
      #expect(AirTrafficCondition(kind: condition.kind, text: condition.text) == condition)
    }
    #expect(AirTrafficCondition.Kind.allCases.filter(\.takesText).count == 4)
  }
}

struct AirTrafficStoreTests {
  @Test func `rules persist and reload in order`() throws {
    let defaults = try freshDefaults()
    let store = AirTrafficStore(defaults: defaults)
    #expect(store.add(AirTrafficRule(id: "a", condition: .site(host: "a.com"), target: .incognito)))
    #expect(store.add(AirTrafficRule(id: "b", condition: .contains(text: "news"), target: .space(id: "work"))))
    #expect(!store.add(AirTrafficRule(id: "a", condition: .anyLink, target: .incognito)))
    store.setEnabled(id: "a", false)
    store.update(AirTrafficRule(id: "b", condition: .contains(text: "sport"), target: .space(id: "home")))
    let reloaded = AirTrafficStore(defaults: defaults)
    #expect(reloaded.rules.map(\.id) == ["a", "b"])
    #expect(reloaded.rules.first?.enabled == false)
    #expect(reloaded.rules.last?.condition == .contains(text: "sport"))
    #expect(reloaded.rules.last?.target == .space(id: "home"))
  }

  @Test func `reordering follows list move semantics`() throws {
    let store = AirTrafficStore(defaults: try freshDefaults())
    for id in ["a", "b", "c", "d"] { store.add(AirTrafficRule(id: id, condition: .anyLink, target: .incognito)) }
    store.move(fromOffsets: IndexSet(integer: 0), toOffset: 3)
    #expect(store.rules.map(\.id) == ["b", "c", "a", "d"])
    store.move(fromOffsets: IndexSet(integer: 3), toOffset: 0)
    #expect(store.rules.map(\.id) == ["d", "b", "c", "a"])
    store.move(fromOffsets: IndexSet([0, 1]), toOffset: 4)
    #expect(store.rules.map(\.id) == ["c", "a", "d", "b"])
    store.remove(atOffsets: IndexSet(integer: 0))
    #expect(store.rules.map(\.id) == ["a", "d", "b"])
    store.remove(ids: ["d", "missing"])
    #expect(store.rules.map(\.id) == ["a", "b"])
  }

  @Test func `the store holds at most one hundred rules`() throws {
    let store = AirTrafficStore(defaults: try freshDefaults())
    for index in 0..<AirTrafficStore.mostRules { #expect(store.add(AirTrafficRule(id: "r\(index)", condition: .anyLink, target: .incognito))) }
    #expect(!store.canAdd)
    #expect(!store.add(AirTrafficRule(id: "extra", condition: .anyLink, target: .incognito)))
    #expect(store.rules.count == 100)
  }

  @Test func `damaged storage starts empty`() throws {
    let defaults = try freshDefaults()
    defaults.set(Data("nope".utf8), forKey: AirTrafficStore.defaultsKey)
    #expect(AirTrafficStore(defaults: defaults).rules.isEmpty)
  }

  @Test func `the target comes from the first matching rule`() throws {
    let store = AirTrafficStore(defaults: try freshDefaults())
    store.add(AirTrafficRule(id: "bank", condition: .site(host: "bank.example"), target: .incognito))
    store.add(AirTrafficRule(id: "work", condition: .contains(text: "jira"), target: .space(id: "work")))
    #expect(store.target(for: "https://login.bank.example/") == .incognito)
    #expect(store.target(for: "https://acme.atlassian.net/jira/1") == .space(id: "work"))
    #expect(store.target(for: "https://example.com") == nil)
  }
}

struct AirTrafficRoutingTests {
  func routedModel(rules: [AirTrafficRule]) throws -> (AppModel, AirTrafficStore) {
    let model = AppModel(core: PreviewCoreServices.demo(), signer: SignedWith(key: "secret"), toastClock: ManualClock())
    let store = AirTrafficStore(defaults: try freshDefaults())
    for rule in rules { store.add(rule) }
    model.airTraffic = store
    return (model, store)
  }

  @Test func `an incognito rule opens the link in an incognito tab`() throws {
    let (model, _) = try routedModel(rules: [AirTrafficRule(condition: .site(host: "bank.example"), target: .incognito)])
    model.receive(url: try #require(URL(string: "https://bank.example/login")))
    #expect(model.shell.surface == .browsing)
    #expect(model.selectedTab?.url == "https://bank.example/login")
    #expect(model.selectedTab?.isPrivate == true)
    #expect(model.isIncognito)
  }

  @Test func `a space rule moves the new tab into its space`() throws {
    let (model, _) = try routedModel(rules: [AirTrafficRule(condition: .site(host: "github.com"), target: .space(id: "work"))])
    var moves: [String] = []
    model.moveTabToSpace = { tab, space in
      moves.append(tab + "|" + space)
      return true
    }
    model.receive(url: try #require(URL(string: "https://gist.github.com/a")))
    let selected = try #require(model.tabs.selectedId)
    #expect(moves == [selected + "|work"])
    #expect(model.selectedTab?.isPrivate == false)
    #expect(!model.isIncognito)
    #expect(model.toasts.current == nil)
  }

  @Test func `a missing space keeps the tab here and says so`() throws {
    let (model, _) = try routedModel(rules: [AirTrafficRule(condition: .site(host: "github.com"), target: .space(id: "gone"))])
    model.moveTabToSpace = { _, _ in false }
    model.receive(url: try #require(URL(string: "https://github.com/a")))
    #expect(model.shell.surface == .browsing)
    #expect(model.selectedTab?.url == "https://github.com/a")
    #expect(model.selectedTab?.isPrivate == false)
    #expect(model.toasts.current?.key == "space-unavailable")
    #expect(model.toasts.current?.tone == .warning)
  }

  @Test func `a failed incognito open keeps the current mode`() async throws {
    let core = PreviewCoreServices.demo()
    let model = AppModel(core: core, toastClock: ManualClock())
    let store = AirTrafficStore(defaults: try freshDefaults())
    store.add(AirTrafficRule(condition: .site(host: "bank.example"), target: .incognito))
    model.airTraffic = store
    let url = try core.validateExternalUrl("https://bank.example/login", source: .typed)
    await core.close()
    #expect(model.openRouted(url) == .incognito)
    #expect(!model.isIncognito)
    #expect(model.selectedTab?.isPrivate != true)
  }

  @Test func `a failed normal open leaves incognito on`() async throws {
    let core = PreviewCoreServices.demo()
    let model = AppModel(core: core, toastClock: ManualClock())
    model.airTraffic = AirTrafficStore(defaults: try freshDefaults())
    model.isIncognito = true
    let url = try core.validateExternalUrl("https://example.com/", source: .typed)
    await core.close()
    #expect(model.openRouted(url) == nil)
    #expect(model.isIncognito)
  }

  @Test func `links no rule matches open normally`() throws {
    let (model, _) = try routedModel(rules: [AirTrafficRule(condition: .site(host: "github.com"), target: .incognito)])
    var moved = false
    model.moveTabToSpace = { _, _ in
      moved = true
      return true
    }
    model.isIncognito = true
    model.receive(url: try #require(URL(string: "https://example.com")))
    #expect(model.selectedTab?.isPrivate == false)
    #expect(!model.isIncognito)
    #expect(!moved)
  }

  @Test func `disabled rules never route`() throws {
    let (model, _) = try routedModel(rules: [AirTrafficRule(enabled: false, condition: .anyLink, target: .incognito)])
    model.receive(url: try #require(URL(string: "https://example.com")))
    #expect(model.selectedTab?.isPrivate == false)
  }

  @Test func `handoff links follow the rules too`() throws {
    let (model, _) = try routedModel(rules: [AirTrafficRule(condition: .anyLink, target: .incognito)])
    let activity = NSUserActivity(activityType: NSUserActivityTypeBrowsingWeb)
    activity.webpageURL = URL(string: "https://example.com/handoff")
    model.receive(userActivity: activity)
    #expect(model.selectedTab?.isPrivate == true)
  }
}

nonisolated struct LegacyStartPreferences: Codable {
  var hidden: Set<StartSection>
  var backdrop: StartBackdrop
}

struct StartPreferencesTests {
  @Test func `no section shows by default on the space backdrop`() {
    let preferences = StartPreferences.standard
    #expect(preferences.shownSections.isEmpty)
    #expect(preferences.visibleSections(incognito: false, searching: false).isEmpty)
    #expect(preferences.backdrop == .space)
  }

  @Test func `sections hide in incognito and while searching`() {
    let preferences = StartPreferences(shown: [.readingList, .bookmarks])
    #expect(preferences.visibleSections(incognito: false, searching: false) == [.readingList, .bookmarks])
    #expect(preferences.visibleSections(incognito: true, searching: false).isEmpty)
    #expect(preferences.visibleSections(incognito: false, searching: true).isEmpty)
  }

  @Test func `choices persist across launches`() throws {
    let defaults = try freshDefaults()
    let store = StartPreferencesStore(defaults: defaults)
    store.set(.history, shown: true)
    store.set(.readingList, shown: true)
    store.setBackdrop(.preset(.green))
    let reloaded = StartPreferencesStore(defaults: defaults)
    #expect(reloaded.preferences.shownSections == [.readingList, .history])
    #expect(reloaded.preferences.backdrop == .preset(.green))
    reloaded.reset()
    #expect(StartPreferencesStore(defaults: defaults).preferences == .standard)
  }

  @Test func `saved preferences from before opt in show no sections but keep the backdrop`() throws {
    let defaults = try freshDefaults()
    let legacy = try JSONEncoder().encode(LegacyStartPreferences(hidden: [], backdrop: .preset(.blue)))
    defaults.set(legacy, forKey: StartPreferencesStore.defaultsKey)
    let preferences = StartPreferencesStore(defaults: defaults).preferences
    #expect(preferences.shownSections.isEmpty)
    #expect(preferences.backdrop == .preset(.blue))
  }

  @Test func `damaged preferences fall back to the default`() throws {
    let defaults = try freshDefaults()
    defaults.set(Data("{".utf8), forKey: StartPreferencesStore.defaultsKey)
    #expect(StartPreferencesStore(defaults: defaults).preferences == .standard)
  }

  @Test func `the backdrop follows the space or a preset`() {
    let space = SpaceLook(preset: .orange)
    #expect(StartBackdrop.space.look(space: space) == space)
    #expect(StartBackdrop.preset(.blue).look(space: space) == SpaceLook(preset: .blue))
    #expect(StartBackdrop.curated.first == .space)
    #expect(Set(StartBackdrop.curated).count == StartBackdrop.curated.count)
  }

  @Test func `see all opens the matching library section`() {
    #expect(StartSection.readingList.librarySection == .readingList)
    #expect(StartSection.bookmarks.librarySection == .bookmarks)
    #expect(StartSection.history.librarySection == .history)
    #expect(SheetRoute.library(.readingList).id == "library:readingList")
    #expect(LaunchOptions.sheet(named: "readingList") == .library(.readingList))
  }
}
