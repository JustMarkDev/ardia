import ArdiaDesign
import ArdiaShell
import Foundation
import Testing
@testable import ArdiaSettings

struct AirTrafficSettingsTests {
  let spaces = [
    SpaceEntry(id: "home", name: "Home", look: SpaceLook(preset: .blue)),
    SpaceEntry(id: "work", name: "Work", look: SpaceLook(preset: .orange)),
  ]

  @Test func `the page has a route under General`() {
    #expect(SettingsPage(name: "airTraffic") == .airTraffic)
    #expect(SettingsPage.airTraffic.title == "Air Traffic Control")
    #expect(SettingsPage.airTraffic.parents == [.general])
    #expect(SettingsPage.airTraffic.tile.systemImage == "airplane")
    #expect(SettingsPage.airTraffic.isOffered(SettingsOffers(sync: false)))
    #expect(SettingsSearchIndex(services: DemoSettingsServices()).matches("air traffic").first?.page == .airTraffic)
  }

  @Test func `a new rule starts as an empty site rule for the first space`() {
    let draft = AirTrafficDraft(newRuleTargeting: AirTrafficCopy.defaultTarget(spaces: spaces), id: "new")
    #expect(draft.isNew)
    #expect(draft.kind == .site)
    #expect(draft.target == .space(id: "home"))
    #expect(draft.needsText)
    #expect(draft.shownProblem("type a site like example.com") == nil)
    #expect(!draft.canSave(problem: nil))
    #expect(AirTrafficCopy.defaultTarget(spaces: []) == .incognito)
  }

  @Test func `drafts tidy what people type before saving`() {
    var draft = AirTrafficDraft(newRuleTargeting: .incognito, id: "r")
    draft.text = "  GitHub.com "
    #expect(draft.condition == .site(host: "github.com"))
    draft.kind = .contains
    #expect(draft.condition == .contains(text: "GitHub.com"))
    draft.kind = .anyLink
    #expect(draft.condition == .anyLink)
    #expect(!draft.needsText)
    #expect(draft.canSave(problem: nil))
    #expect(draft.rule == AirTrafficRule(id: "r", enabled: true, condition: .anyLink, target: .incognito))
  }

  @Test func `site rules store internationalized hosts in their encoded form`() {
    var draft = AirTrafficDraft(newRuleTargeting: .incognito, id: "r")
    draft.text = " Bücher.de "
    #expect(draft.condition == .site(host: "xn--bcher-kva.de"))
    draft.text = "example.com"
    #expect(draft.condition == .site(host: "example.com"))
    #expect(AirTrafficDraft.canonicalHost("bücher.de") == "xn--bcher-kva.de")
    #expect(AirTrafficDraft.canonicalHost("Example.COM") == "example.com")
    #expect(AirTrafficDraft.canonicalHost("https://bücher.de") == "https://bücher.de")
    draft.kind = .contains
    draft.text = "bücher"
    #expect(draft.condition == .contains(text: "bücher"))
  }

  @Test func `pasted rule text is capped for every text condition`() {
    let huge = String(repeating: "a", count: 100_000) + "*"
    for kind in AirTrafficCondition.Kind.allCases where kind.takesText {
      var draft = AirTrafficDraft(newRuleTargeting: .incognito, id: "r")
      draft.kind = kind
      draft.text = huge
      let stored = draft.text.count
      let saved = draft.condition.text.count
      #expect(stored == AirTrafficDraft.mostTextLength)
      #expect(saved <= AirTrafficDraft.mostTextLength)
    }
    let long = AirTrafficRule(id: "x", condition: .pattern(pattern: huge), target: .incognito)
    let loaded = AirTrafficDraft(rule: long)
    #expect(loaded.text.count == AirTrafficDraft.mostTextLength)
    #expect(loaded.rule.condition.text.count == AirTrafficDraft.mostTextLength)
    #expect(AirTrafficDraft.capped("short") == "short")
  }

  @Test func `editing an existing rule keeps its id and settings`() {
    let rule = AirTrafficRule(id: "x", enabled: false, condition: .pattern(pattern: "*://*.figma.com/*"), target: .space(id: "work"))
    let draft = AirTrafficDraft(rule: rule)
    #expect(!draft.isNew)
    #expect(draft.kind == .pattern)
    #expect(draft.text == "*://*.figma.com/*")
    #expect(draft.rule == rule)
  }

  @Test func `problems read as sentences and block saving`() {
    var draft = AirTrafficDraft(newRuleTargeting: .incognito, id: "r")
    draft.text = "https://example.com"
    let problem = "type a site like example.com"
    #expect(draft.shownProblem(problem) == "Type a site like example.com.")
    #expect(!draft.canSave(problem: problem))
    #expect(AirTrafficDraft.sentence("keep it under 2048 characters") == "Keep it under 2048 characters.")
    #expect(AirTrafficDraft.sentence("Done.") == "Done.")
    #expect(AirTrafficDraft.sentence("") == "")
  }

  @Test func `targets read with their space names`() {
    #expect(AirTrafficCopy.targetTitle(.space(id: "work"), spaces: spaces) == "Work")
    #expect(AirTrafficCopy.targetTitle(.space(id: "gone"), spaces: spaces) == "Missing Space")
    #expect(AirTrafficCopy.targetTitle(.incognito, spaces: spaces) == "Incognito")
    #expect(AirTrafficCopy.targetSymbol(.incognito) == "eyes")
    #expect(AirTrafficCopy.countLine(3) == "3 of 100 rules")
  }

  @Test func `saved drafts route links through the store`() throws {
    let name = "ardia.tests." + UUID().uuidString
    let defaults = try #require(UserDefaults(suiteName: name))
    defaults.removePersistentDomain(forName: name)
    let store = AirTrafficStore(defaults: defaults)
    var draft = AirTrafficDraft(newRuleTargeting: .space(id: "work"), id: "jira")
    draft.kind = .contains
    draft.text = "jira"
    #expect(draft.canSave(problem: store.problem(with: draft.condition)))
    store.add(draft.rule)
    #expect(store.target(for: "https://acme.atlassian.net/jira/browse/A-1") == .space(id: "work"))
    draft = AirTrafficDraft(rule: try #require(store.rules.first))
    draft.target = .incognito
    store.update(draft.rule)
    #expect(store.target(for: "https://acme.atlassian.net/jira/browse/A-1") == .incognito)
  }
}
